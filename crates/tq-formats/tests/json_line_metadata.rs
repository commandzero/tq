//! External construction and opt-in behavior of JSON line metadata.

use tq_formats::{
    DecodeOptions, InputFormat, InputRepresentation, NativeFormat, NativeInputObservation,
    decode_bytes,
};

const JSON: &[u8] = b"1\n2";

fn existing_decode_options() -> DecodeOptions {
    DecodeOptions {
        format: InputFormat::Json,
        maximum_source_bytes: 1024,
        maximum_frame_bytes: 1024,
        maximum_depth: 16,
        maximum_token_bytes: 128,
        maximum_line_bytes: 128,
        maximum_fields: 16,
        toon: tq_toon::DecoderConfig::default(),
    }
}

#[test]
fn existing_decode_options_literal_preserves_physical_lines() {
    let documents = decode_bytes(JSON, "input.json", existing_decode_options()).unwrap();
    assert_eq!(documents[1].line_number, 2);
}

#[test]
fn selected_json_document_input_can_use_jq_line_numbers() {
    let mut source = NativeFormat::Json
        .select_input(existing_decode_options(), InputRepresentation::Documents)
        .unwrap()
        .with_jq_json_line_numbers(true)
        .open(JSON, "input.json");
    for _ in 0..2 {
        let Some(NativeInputObservation::Document(document)) = source.next_observation().unwrap()
        else {
            panic!("expected a JSON document");
        };
        assert_eq!(document.line_number, 1);
    }
}
