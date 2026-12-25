//! Input settings derived from the command and resolved query.

use std::ops::Deref;

use tq_formats::{FormatError, InputFormat, InputRepresentation, NativeFormat, SelectedInput};

use super::input::decode_options;
use crate::RunOptions;

pub(super) struct DocumentReadOptions<'a> {
    run: &'a RunOptions,
    pub(super) jq_json_line_numbers: bool,
}

impl<'a> DocumentReadOptions<'a> {
    pub(super) fn new(run: &'a RunOptions, jq_json_line_numbers: bool) -> Self {
        Self {
            run,
            jq_json_line_numbers,
        }
    }

    pub(super) fn with_run<'b>(&self, run: &'b RunOptions) -> DocumentReadOptions<'b> {
        DocumentReadOptions::new(run, self.jq_json_line_numbers)
    }

    pub(super) fn select_documents(
        &self,
        format: InputFormat,
    ) -> Result<SelectedInput, FormatError> {
        NativeFormat::from_input(format)
            .ok_or_else(|| FormatError::Parse {
                format,
                message: "missing committed input format".to_owned(),
            })?
            .select_input(decode_options(self, format), InputRepresentation::Documents)
            .map(|input| input.with_jq_json_line_numbers(self.jq_json_line_numbers))
    }
}

impl Deref for DocumentReadOptions<'_> {
    type Target = RunOptions;

    fn deref(&self) -> &Self::Target {
        self.run
    }
}
