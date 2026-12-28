//! Validated color reports and stable, authored-page rendering.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    error::Error,
    fmt::Write as _,
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use tq_test_support::benchmark::{
    EnvironmentManifest, MeasuredOutcome, MeasuredStatus, replace_results_region,
};

pub const CASES: [(&str, &str, &str); 4] = [
    ("document-json-identity", "json", "."),
    (
        "json-projection",
        "json",
        ".features[] | {id, mag: .properties.mag, place: .properties.place}",
    ),
    ("identity-transcode", "toon", "."),
    ("sequence-transcode", "toon-seq", "."),
];

#[derive(Deserialize, Serialize)]
pub struct ColorReport {
    pub source: PathBuf,
    pub source_bytes: u64,
    pub binary: PathBuf,
    #[serde(default)]
    pub source_sha256: Option<String>,
    #[serde(default)]
    pub binary_sha256: Option<String>,
    #[serde(default)]
    pub environment: Option<EnvironmentManifest>,
    pub preflight: String,
    pub warmups: usize,
    pub measured_samples: usize,
    pub rows: Vec<ColorRow>,
}

#[derive(Deserialize, Serialize)]
pub struct ColorRow {
    pub case: String,
    pub flag: String,
    pub stripped_correctness: String,
    /// Whether the correctness capture contained generated SGR. Missing evidence
    /// in older reports is rejected rather than inferred from the requested flag.
    #[serde(default)]
    pub color_present: Option<bool>,
    pub samples: Vec<MeasuredOutcome>,
}

pub fn sha256(path: &Path) -> Result<String, Box<dyn Error>> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(buffer.get(..count).ok_or("invalid read length")?);
    }
    let mut digest = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(digest, "{byte:02x}")?;
    }
    Ok(digest)
}

fn sgr_length(bytes: &[u8]) -> Option<usize> {
    let tail = bytes.strip_prefix(b"\x1b[")?;
    let parameters = tail
        .iter()
        .take_while(|b| b.is_ascii_digit() || **b == b';')
        .count();
    (tail.get(parameters) == Some(&b'm')).then(|| parameters.checked_add(3))?
}

/// Match exact plain content, allowing only additional complete SGR tokens.
/// Treat literal SGR tokens atomically so their ESC prefix cannot be mistaken
/// for part of a generated style. Other escapes remain ordinary content.
/// Returns whether at least one additional SGR token was observed.
pub fn check_colored_output(plain: &[u8], colored: &[u8]) -> Result<bool, Box<dyn Error>> {
    let mut plain = plain;
    let mut colored = colored;
    let mut added_sgr = false;
    while !colored.is_empty() {
        let sgr = sgr_length(colored);
        let (token, rest) = colored
            .split_at_checked(sgr.unwrap_or(1))
            .ok_or("invalid color token")?;
        colored = rest;
        let expected_length = sgr_length(plain).unwrap_or(1);
        if let Some((expected, rest)) = plain.split_at_checked(expected_length)
            && token == expected
        {
            plain = rest;
        } else if sgr.is_some() {
            added_sgr = true;
        } else {
            return Err("colored output changed plain content".into());
        }
    }
    if !plain.is_empty() {
        return Err("colored output omitted plain content".into());
    }
    Ok(added_sgr)
}

pub fn checked_sample(sample: &MeasuredOutcome) -> Result<(), Box<dyn Error>> {
    if sample.status != MeasuredStatus::Exited
        || sample.exit_code != Some(0)
        || sample.wall_time_micros == 0
        || sample.user_cpu_micros.is_none()
        || sample.system_cpu_micros.is_none()
        || sample.peak_rss_bytes.is_none_or(|n| n == 0)
        || !matches!(
            sample.rss_provenance.label(),
            "darwin-wait4" | "linux-wait4"
        )
        || sample.measurement_protocol.worker.is_none()
    {
        return Err("color report requires successful timed samples with native worker RSS".into());
    }
    Ok(())
}

fn validate(report: &ColorReport) -> Result<(), Box<dyn Error>> {
    if report.rows.len() != 8 || report.measured_samples == 0 || report.source_bytes == 0 {
        return Err("incomplete color report".into());
    }
    let first = report
        .rows
        .first()
        .and_then(|r| r.samples.first())
        .ok_or("missing samples")?;
    let mut seen = BTreeSet::new();
    for row in &report.rows {
        if row.color_present != Some(row.flag == "-C") {
            return Err(
                "missing or inconsistent color-presence evidence; remeasure the report".into(),
            );
        }
        if !CASES.iter().any(|(case, _, _)| *case == row.case)
            || !matches!(row.flag.as_str(), "-M" | "-C")
            || !seen.insert((&row.case, &row.flag))
            || row.stripped_correctness != "byte-identical"
            || row.samples.len() != report.measured_samples
        {
            return Err("invalid or duplicate color row".into());
        }
        let reference = row.samples.first().ok_or("missing row samples")?;
        for sample in &row.samples {
            checked_sample(sample)?;
            if sample.rss_provenance.label() != report.preflight
                || sample.output_bytes != reference.output_bytes
                || sample.measurement_protocol != first.measurement_protocol
            {
                return Err("inconsistent color sample provenance or output size".into());
            }
        }
    }
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
#[allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "Callers pass nonempty sorted samples. For even lengths the midpoint is at least one and both central indices exist."
)]
fn median(row: &ColorRow, metric: fn(&MeasuredOutcome) -> f64) -> f64 {
    let mut samples = row.samples.iter().map(metric).collect::<Vec<_>>();
    samples.sort_by(f64::total_cmp);
    let middle = samples.len() / 2;
    if samples.len() % 2 == 0 {
        samples[middle - 1].midpoint(samples[middle])
    } else {
        samples[middle]
    }
}

fn cell(value: &str) -> String {
    value.replace('|', "\\|").replace(['\n', '\r'], " ")
}

pub fn render_reports(page: &Path, reports: &[ColorReport]) -> Result<(), Box<dyn Error>> {
    if reports.len() != 2 {
        return Err("supply week and month reports, in that order".into());
    }
    for report in reports {
        validate(report)?;
    }
    let generated = render(reports)?;
    let source = fs::read_to_string(page)?;
    let updated = replace_results_region(page, &source, &generated)?;
    // All reports and markers are validated before replacing the page.
    fs::write(page, updated)?;
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn render(reports: &[ColorReport]) -> Result<String, std::fmt::Error> {
    let mut output = String::from(
        "Generated from correctness-gated color reports. Lower time and RSS are better.\n\n",
    );
    for (label, report) in ["Week", "Month"].into_iter().zip(reports) {
        writeln!(
            output,
            "### {label}\n\nInput: {} bytes. Warmups: {}. Measured samples per row: {}. RSS collector: `{}`.\n",
            report.source_bytes,
            report.warmups,
            report.measured_samples,
            cell(&report.preflight)
        )?;
        if let Some(host) = &report.environment {
            writeln!(
                output,
                "Host: {} / {} / {}; kernel: {}; logical CPUs: {}; RAM bytes: {}; build: {}. Recorded: {}.\n",
                cell(host.cpu_model.as_deref().unwrap_or("not recorded")),
                cell(&host.os),
                cell(&host.architecture),
                cell(host.kernel.as_deref().unwrap_or("not recorded")),
                host.logical_cpus
                    .map_or_else(|| "not recorded".into(), |n| n.to_string()),
                host.memory_bytes
                    .map_or_else(|| "not recorded".into(), |n| n.to_string()),
                cell(&host.compiler_profile),
                cell(&host.collected_at)
            )?;
        } else {
            output.push_str("Host/build metadata was not recorded in this legacy raw report. No current-host metadata is substituted.\n\n");
        }
        output.push_str("| Case | Plain ms | Color ms | Time ratio | Plain RSS MiB | Color RSS MiB | Plain bytes | Color bytes |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for (case, _, _) in CASES {
            let plain = report
                .rows
                .iter()
                .find(|r| r.case == case && r.flag == "-M")
                .ok_or(std::fmt::Error)?;
            let color = report
                .rows
                .iter()
                .find(|r| r.case == case && r.flag == "-C")
                .ok_or(std::fmt::Error)?;
            #[allow(
                clippy::as_conversions,
                reason = "Formatting measured counts to one decimal place intentionally rounds to floating point."
            )]
            let time = |s: &MeasuredOutcome| s.wall_time_micros as f64 / 1000.0;
            #[allow(
                clippy::as_conversions,
                reason = "Formatting measured counts to one decimal place intentionally rounds to floating point."
            )]
            let rss =
                |s: &MeasuredOutcome| s.peak_rss_bytes.unwrap_or_default() as f64 / 1_048_576.0;
            let plain_ms = median(plain, time);
            let color_ms = median(color, time);
            writeln!(
                output,
                "| {case} | {plain_ms:.1} | {color_ms:.1} | {:.2}× | {:.1} | {:.1} | {} | {} |",
                color_ms / plain_ms,
                median(plain, rss),
                median(color, rss),
                plain.samples.first().ok_or(std::fmt::Error)?.output_bytes,
                color.samples.first().ok_or(std::fmt::Error)?.output_bytes
            )?;
        }
        output.push('\n');
    }
    Ok(output.trim_end().into())
}

#[cfg(test)]
mod tests;
