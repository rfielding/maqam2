//! core's [`NamModel`] over maqam-nam's [`maqam_nam::Model`]: what `SetNamModel` carries.
//! Built off the audio thread (parse, validate, allocate, pre-touch, `nam.md` 7.1); the engine
//! calls it once per block (never once per frame).

use std::any::Any;

use maqam_core::audio::{NamModel, NamModelBox};

/// A built capture ready for the audio thread.
pub struct NamCapture {
    pub model: maqam_nam::Model,
}

impl NamModel for NamCapture {
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        self.model.process(input, output);
    }

    fn reset(&mut self) {
        self.model.reset();
    }

    fn expected_sample_rate(&self) -> Option<f64> {
        Some(self.model.sample_rate())
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Build a capture from the bytes of a `.nam` file, prepared for blocks of up to
/// `max_block` frames (the engine's chunk) and pre-touched. Not real time.
pub fn build_capture(bytes: &[u8], max_block: usize) -> Result<NamModelBox, maqam_nam::LoadError> {
    let mut model = maqam_nam::Model::from_bytes(bytes)?;
    if max_block != model.max_frames() {
        model.prepare(max_block);
    }
    Ok(Box::new(NamCapture { model }))
}
