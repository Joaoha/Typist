// Re-export all audio components
pub mod capture;
mod device;
#[cfg(target_os = "macos")]
mod macos_tap;
mod recorder;
mod resampler;
mod utils;
mod visualizer;

pub use device::{list_input_devices, list_output_devices, CpalDeviceInfo};
#[cfg(target_os = "macos")]
pub use macos_tap::microphone_pids;
pub use recorder::{is_microphone_access_denied, is_no_input_device_error, AudioRecorder};
pub use resampler::FrameResampler;
pub use utils::{read_wav_samples, save_wav_file, verify_wav_file};
pub use visualizer::AudioVisualiser;
