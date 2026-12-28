//! Dictation: the microphone is heard, and this PC writes down what was said. Nothing leaves the PC, and no sound is
//! ever written to the disk. The only thing fetched is the model, once, when the person asks for it.

pub mod engine;
pub mod mic;
pub mod model;
pub mod take;
pub mod wav;
