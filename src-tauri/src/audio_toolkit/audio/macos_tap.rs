//! System audio on macOS through a Core Audio process tap (macOS 14.4+),
//! and which processes are using a microphone (for call detection).
//!
//! A global tap mixes everything the computer plays (except Typist itself)
//! down to stereo. Taps cannot be read directly, so the tap is placed in a
//! private aggregate device, which is then read with an IO block like any
//! other input. The aggregate device exists only inside this process and is
//! destroyed with the tap when the capture stops.
//!
//! The first tap asks the user for "System Audio Recording" permission
//! (`NSAudioCaptureUsageDescription` in `Info.plist`). Until it is granted
//! the tap delivers silence rather than an error.
//!
//! Modelled on cpal 0.18's CoreAudio loopback
//! (`src/host/coreaudio/macos/loopback.rs`) and Apple's "Capturing system
//! audio with Core Audio taps" sample. cpal itself stays on 0.16 here: the
//! patched rodio is built against it and two cpal versions cannot share the
//! ALSA native library.

use std::ffi::{c_void, CStr};
use std::mem::size_of;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_core_audio::{
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioDevicePropertyNominalSampleRate,
    kAudioHardwarePropertyProcessObjectList, kAudioHardwarePropertyTranslatePIDToProcessObject,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
    kAudioObjectUnknown, kAudioProcessPropertyIsRunningInput, kAudioProcessPropertyPID,
    kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey, kAudioTapPropertyFormat,
    AudioDeviceCreateIOProcIDWithBlock, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID,
    AudioDeviceStart, AudioDeviceStop, AudioHardwareCreateAggregateDevice,
    AudioHardwareCreateProcessTap, AudioHardwareDestroyAggregateDevice,
    AudioHardwareDestroyProcessTap, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize,
    AudioObjectID, AudioObjectPropertyAddress, AudioObjectPropertySelector,
    AudioObjectSetPropertyData, CATapDescription, CATapMuteBehavior,
};
use objc2_core_audio_types::{
    kAudioFormatFlagIsFloat, kAudioFormatLinearPCM, AudioBuffer, AudioBufferList,
    AudioStreamBasicDescription, AudioTimeStamp,
};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{
    NSArray, NSDictionary, NSNumber, NSOperatingSystemVersion, NSProcessInfo, NSString,
};

use super::capture::{mix_down, SampleSink};

/// Taps arrived in macOS 14.2; 14.4 fixed the aggregate-device reads they
/// rely on.
const MIN_MACOS: NSOperatingSystemVersion = NSOperatingSystemVersion {
    majorVersion: 14,
    minorVersion: 4,
    patchVersion: 0,
};

/// Keeps aggregate-device UIDs unique when a meeting is restarted quickly.
static INSTANCE: AtomicU32 = AtomicU32::new(0);

/// Whether this macOS has Core Audio process taps.
pub fn is_supported() -> bool {
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(MIN_MACOS)
}

type IoBlock = RcBlock<
    dyn Fn(
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
    ),
>;

/// A running system-audio tap. Stops and tears everything down on
/// [`SystemTap::stop`] or when dropped; the sink is dropped with it.
pub struct SystemTap {
    tap_id: AudioObjectID,
    aggregate_id: AudioObjectID,
    proc_id: AudioDeviceIOProcID,
    /// Core Audio holds its own copy of the block until the IO proc is
    /// destroyed; this one is released only after that.
    block: Option<IoBlock>,
    sample_rate: u32,
    channels: u32,
}

// SAFETY: the IDs are plain integers and the IO proc is a C function
// pointer. The block is never called or cloned from Rust; it is only
// dropped, after Core Audio has released its copy (see `stop`). Everything
// it captures (a `Mutex` around a `Send` sink) is `Send`.
unsafe impl Send for SystemTap {}

impl SystemTap {
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn description(&self) -> String {
        format!("Core Audio system tap ({} ch)", self.channels)
    }

    pub fn stop(&mut self) {
        // SAFETY: each ID was created by `start` and is reset to "unknown"
        // here, so it is stopped and destroyed exactly once. Stopping and
        // destroying the IO proc waits for a callback in flight to finish.
        unsafe {
            if self.proc_id.is_some() {
                AudioDeviceStop(self.aggregate_id, self.proc_id);
                AudioDeviceDestroyIOProcID(self.aggregate_id, self.proc_id);
                self.proc_id = None;
            }
            if self.aggregate_id != kAudioObjectUnknown {
                AudioHardwareDestroyAggregateDevice(self.aggregate_id);
                self.aggregate_id = kAudioObjectUnknown;
            }
            if self.tap_id != kAudioObjectUnknown {
                AudioHardwareDestroyProcessTap(self.tap_id);
                self.tap_id = kAudioObjectUnknown;
            }
        }
        if self.block.take().is_some() {
            log::debug!("Meeting system-audio tap stopped");
        }
    }
}

impl Drop for SystemTap {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start capturing what the computer plays. `sink` receives mono `f32`
/// blocks at [`SystemTap::sample_rate`].
pub fn start(sink: SampleSink) -> Result<SystemTap, String> {
    if !is_supported() {
        return Err("System audio capture needs macOS 14.4 or later".to_string());
    }

    // Build up the tap in a struct whose Drop undoes whatever was created,
    // so every early return below cleans up.
    let mut tap = SystemTap {
        tap_id: kAudioObjectUnknown,
        aggregate_id: kAudioObjectUnknown,
        proc_id: None,
        block: None,
        sample_rate: 0,
        channels: 0,
    };

    // 1. A global stereo tap of every process except Typist itself (its
    //    feedback sounds do not belong in the transcript).
    let excluded: Retained<NSArray<NSNumber>> = match own_process_object() {
        Some(id) => NSArray::from_retained_slice(&[NSNumber::new_u32(id)]),
        None => NSArray::new(),
    };
    let instance = INSTANCE.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    // SAFETY: plain Objective-C initialiser and setters on a fresh object.
    let description = unsafe {
        let d = CATapDescription::initStereoGlobalTapButExcludeProcesses(
            CATapDescription::alloc(),
            &excluded,
        );
        // Keep playing to the speakers while tapped.
        d.setMuteBehavior(CATapMuteBehavior::Unmuted);
        d.setName(&NSString::from_str("Typist meeting audio"));
        d.setPrivate(true);
        d
    };
    let mut tap_id: AudioObjectID = kAudioObjectUnknown;
    // SAFETY: `description` is a valid tap description; `tap_id` is a valid
    // out pointer.
    check(
        unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut tap_id) },
        "create the system audio tap",
    )?;
    tap.tap_id = tap_id;

    let format: AudioStreamBasicDescription =
        get_property(tap.tap_id, kAudioTapPropertyFormat, None)
            .map_err(|status| format!("Failed to read the tap format (OSStatus {status})"))?;
    if format.mFormatID != kAudioFormatLinearPCM
        || format.mFormatFlags & kAudioFormatFlagIsFloat == 0
        || format.mBitsPerChannel != 32
    {
        return Err(format!(
            "Unsupported system audio tap format (id {:#x}, flags {:#x}, {} bits)",
            format.mFormatID, format.mFormatFlags, format.mBitsPerChannel
        ));
    }
    tap.sample_rate = format.mSampleRate.round() as u32;
    tap.channels = format.mChannelsPerFrame;
    if tap.sample_rate == 0 {
        return Err("The system audio tap reported no sample rate".to_string());
    }

    // 2. A private aggregate device that carries the tap.
    // SAFETY: the tap was just created, so its description has a UUID.
    let tap_uid = unsafe { description.UUID() }.UUIDString();
    let properties = aggregate_properties(
        tap_uid,
        &format!("io.typist.meeting-tap.{pid}.{instance}"),
        "Typist meeting audio",
    );
    let mut aggregate_id: AudioObjectID = kAudioObjectUnknown;
    // SAFETY: `properties` is an NSDictionary, toll-free bridged to
    // CFDictionary; `aggregate_id` is a valid out pointer.
    check(
        unsafe {
            AudioHardwareCreateAggregateDevice(
                &*(Retained::as_ptr(&properties) as *const CFDictionary),
                NonNull::from(&mut aggregate_id),
            )
        },
        "create the system audio device",
    )?;
    tap.aggregate_id = aggregate_id;

    // Run the device at the tap's rate (as Chromium does) and trust what it
    // reports back, so the samples are resampled from the rate they really
    // arrive at.
    let wanted_rate = format.mSampleRate;
    // SAFETY: a valid device and a property value of the declared size.
    let set_status = unsafe {
        AudioObjectSetPropertyData(
            tap.aggregate_id,
            NonNull::from(&address(kAudioDevicePropertyNominalSampleRate)),
            0,
            std::ptr::null(),
            size_of::<f64>() as u32,
            NonNull::from(&wanted_rate).cast(),
        )
    };
    if set_status != 0 {
        log::warn!("Could not set the system audio device rate (OSStatus {set_status})");
    }
    if let Ok(rate) = get_property::<f64>(
        tap.aggregate_id,
        kAudioDevicePropertyNominalSampleRate,
        None,
    ) {
        if rate > 0.0 {
            tap.sample_rate = rate.round() as u32;
        }
    }

    // 3. Read it.
    let state = Mutex::new((sink, Vec::<f32>::new()));
    let block: IoBlock = RcBlock::new(
        move |_now: NonNull<AudioTimeStamp>,
              input: NonNull<AudioBufferList>,
              _input_time: NonNull<AudioTimeStamp>,
              _output: NonNull<AudioBufferList>,
              _output_time: NonNull<AudioTimeStamp>| {
            // SAFETY: Core Audio passes a valid buffer list for the
            // duration of the call.
            let planes = unsafe { float_planes(input) };
            let Ok(mut guard) = state.lock() else {
                return;
            };
            let (sink, mono) = &mut *guard;
            mix_down(&planes, mono);
            if !mono.is_empty() {
                sink(mono);
            }
        },
    );
    let mut proc_id: AudioDeviceIOProcID = None;
    // SAFETY: the block lives in `tap` until the IO proc is destroyed (and
    // Core Audio keeps its own copy until then); no dispatch queue means
    // it is called on the device's IO thread.
    check(
        unsafe {
            AudioDeviceCreateIOProcIDWithBlock(
                NonNull::from(&mut proc_id),
                tap.aggregate_id,
                None,
                RcBlock::as_ptr(&block),
            )
        },
        "attach to the system audio device",
    )?;
    tap.proc_id = proc_id;
    tap.block = Some(block);

    // SAFETY: device and IO proc were created above.
    check(
        unsafe { AudioDeviceStart(tap.aggregate_id, tap.proc_id) },
        "start the system audio device",
    )?;

    log::info!(
        "Meeting system-audio capture started via a Core Audio tap ({} Hz, {} ch)",
        tap.sample_rate,
        tap.channels
    );
    Ok(tap)
}

fn check(status: i32, what: &str) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("Could not {what} (OSStatus {status})"))
    }
}

fn address(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// Read a fixed-size property of an audio object.
fn get_property<T: Copy>(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    qualifier: Option<&[u8]>,
) -> Result<T, i32> {
    let address = address(selector);
    let mut value = std::mem::MaybeUninit::<T>::zeroed();
    let mut size = size_of::<T>() as u32;
    let (qualifier_size, qualifier_ptr) = match qualifier {
        Some(q) => (q.len() as u32, q.as_ptr().cast::<c_void>()),
        None => (0, std::ptr::null()),
    };
    // SAFETY: `value` has room for `size` bytes and the qualifier, when
    // given, is `qualifier_size` bytes long.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            qualifier_size,
            qualifier_ptr,
            NonNull::from(&mut size),
            NonNull::new_unchecked(value.as_mut_ptr().cast::<c_void>()),
        )
    };
    if status != 0 {
        return Err(status);
    }
    if size as usize != size_of::<T>() {
        return Err(-1);
    }
    // SAFETY: Core Audio filled all `size_of::<T>()` bytes, and every `T`
    // used here is plain data valid for any bit pattern.
    Ok(unsafe { value.assume_init() })
}

/// Typist's own Core Audio process object, if it has one yet (a process
/// gets one once it has used audio).
fn own_process_object() -> Option<AudioObjectID> {
    let pid = std::process::id() as i32;
    let id: AudioObjectID = get_property(
        kAudioObjectSystemObject as AudioObjectID,
        kAudioHardwarePropertyTranslatePIDToProcessObject,
        Some(&pid.to_ne_bytes()),
    )
    .ok()?;
    (id != kAudioObjectUnknown).then_some(id)
}

/// PIDs of the processes recording from any input device right now, or
/// `None` before macOS 14.4 (no audio process objects to ask).
pub fn microphone_pids() -> Option<Vec<u32>> {
    if !is_supported() {
        return None;
    }
    let system = kAudioObjectSystemObject as AudioObjectID;
    let list_address = address(kAudioHardwarePropertyProcessObjectList);
    let mut size: u32 = 0;
    // SAFETY: valid address and out pointer.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            system,
            NonNull::from(&list_address),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
        )
    };
    if status != 0 {
        log::debug!("Could not size the audio process list (OSStatus {status})");
        return None;
    }
    let mut processes = vec![kAudioObjectUnknown; size as usize / size_of::<AudioObjectID>()];
    if processes.is_empty() {
        return Some(Vec::new());
    }
    // SAFETY: `processes` has room for `size` bytes.
    let status = unsafe {
        AudioObjectGetPropertyData(
            system,
            NonNull::from(&list_address),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::new_unchecked(processes.as_mut_ptr().cast::<c_void>()),
        )
    };
    if status != 0 {
        log::debug!("Could not read the audio process list (OSStatus {status})");
        return None;
    }
    // The list may have shrunk between the two calls.
    processes.truncate(size as usize / size_of::<AudioObjectID>());
    Some(
        processes
            .into_iter()
            .filter(|&process| {
                get_property::<u32>(process, kAudioProcessPropertyIsRunningInput, None)
                    .is_ok_and(|running| running != 0)
            })
            .filter_map(|process| get_property::<i32>(process, kAudioProcessPropertyPID, None).ok())
            .filter_map(|pid| u32::try_from(pid).ok())
            .collect(),
    )
}

fn cf_key(key: &CStr) -> Retained<NSString> {
    NSString::from_str(key.to_str().unwrap_or_default())
}

/// The aggregate device description:
/// `{ name, uid, private: 1, tapautostart: 1,
///    taps: [{ uid: tap_uid, drift: 1 }] }`.
fn aggregate_properties(
    tap_uid: Retained<NSString>,
    uid: &str,
    name: &str,
) -> Retained<NSDictionary<NSString, AnyObject>> {
    let yes = || -> Retained<AnyObject> { NSNumber::new_bool(true).into() };
    let sub_tap = NSDictionary::<NSString, AnyObject>::from_retained_objects(
        &[
            &*cf_key(kAudioSubTapUIDKey),
            &*cf_key(kAudioSubTapDriftCompensationKey),
        ],
        &[tap_uid.into(), yes()],
    );
    let taps: Retained<AnyObject> = NSArray::from_retained_slice(&[sub_tap]).into();
    NSDictionary::<NSString, AnyObject>::from_retained_objects(
        &[
            &*cf_key(kAudioAggregateDeviceNameKey),
            &*cf_key(kAudioAggregateDeviceUIDKey),
            &*cf_key(kAudioAggregateDeviceIsPrivateKey),
            &*cf_key(kAudioAggregateDeviceTapAutoStartKey),
            &*cf_key(kAudioAggregateDeviceTapListKey),
        ],
        &[
            NSString::from_str(name).into(),
            NSString::from_str(uid).into(),
            yes(),
            yes(),
            taps,
        ],
    )
}

/// The buffers of an IO callback as `f32` slices with their channel counts
/// (one interleaved buffer, or one buffer per channel).
///
/// # Safety
/// `list` must point to a valid `AudioBufferList` of 32-bit float buffers
/// that outlives the returned slices.
unsafe fn float_planes<'a>(list: NonNull<AudioBufferList>) -> Vec<(&'a [f32], usize)> {
    let list = list.as_ptr();
    let count = (*list).mNumberBuffers as usize;
    let buffers: &[AudioBuffer] =
        std::slice::from_raw_parts(std::ptr::addr_of!((*list).mBuffers).cast(), count);
    buffers
        .iter()
        .filter(|b| !b.mData.is_null() && b.mNumberChannels > 0)
        .map(|b| {
            let len = b.mDataByteSize as usize / size_of::<f32>();
            (
                std::slice::from_raw_parts(b.mData as *const f32, len),
                b.mNumberChannels as usize,
            )
        })
        .collect()
}
