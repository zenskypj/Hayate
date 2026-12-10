//! Linux location requests via the system GeoClue service.

use std::{
    ffi::{c_char, c_int, c_void},
    ptr::NonNull,
    sync::{Arc, OnceLock, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::browser::permissions::{Position, Result as Outcome};

use super::super::gtk::{g_cancellable_cancel, g_cancellable_new, g_error_free, g_object_unref};

struct Cancellation(NonNull<c_void>);

// GCancellable can be used from any thread and GLib reference counting is atomic.
unsafe impl Send for Cancellation {}
unsafe impl Sync for Cancellation {}

impl Drop for Cancellation {
    fn drop(&mut self) {
        unsafe {
            g_object_unref(self.0.as_ptr());
        }
    }
}

pub(super) struct Job {
    cancellable: Arc<Cancellation>,
    receiver: mpsc::Receiver<Outcome>,
    deadline: Instant,
}

impl Job {
    pub(super) fn start(precise: bool, timeout_ms: u32) -> Option<Self> {
        let cancellable = Arc::new(Cancellation(NonNull::new(unsafe { g_cancellable_new() })?));
        let worker = cancellable.clone();
        let (send, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("hayate-geoclue".into())
            .spawn(move || {
                let outcome =
                    locate(&worker, precise).map_or(Outcome::Unavailable, Outcome::Position);
                let _ = send.send(outcome);
            })
            .ok()?;
        Some(Self {
            cancellable,
            receiver,
            deadline: Instant::now() + Duration::from_millis(u64::from(timeout_ms.min(25_000))),
        })
    }

    pub(super) fn result(&self) -> Option<Outcome> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Disconnected) => Some(Outcome::Unavailable),
            Err(mpsc::TryRecvError::Empty) if self.deadline <= Instant::now() => {
                Some(Outcome::Timeout)
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            g_cancellable_cancel(self.cancellable.0.as_ptr());
        }
    }
}

fn locate(cancellable: &Cancellation, precise: bool) -> Option<Position> {
    type Create =
        unsafe extern "C" fn(*const c_char, c_int, *mut c_void, *mut *mut c_void) -> *mut c_void;
    type GetLocation = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type Coordinate = unsafe extern "C" fn(*mut c_void) -> f64;
    // GLib keeps GeoClue's registered types after the request and may run their
    // callbacks later. Keep the optional system library loaded for the process.
    static LIBRARY: OnceLock<Option<libloading::Library>> = OnceLock::new();
    unsafe {
        let library = LIBRARY
            .get_or_init(|| libloading::Library::new("libgeoclue-2.so.0").ok())
            .as_ref()?;
        let create = library.get::<Create>(b"gclue_simple_new_sync\0").ok()?;
        let get_location = library
            .get::<GetLocation>(b"gclue_simple_get_location\0")
            .ok()?;
        let latitude = library
            .get::<Coordinate>(b"gclue_location_get_latitude\0")
            .ok()?;
        let longitude = library
            .get::<Coordinate>(b"gclue_location_get_longitude\0")
            .ok()?;
        let accuracy = library
            .get::<Coordinate>(b"gclue_location_get_accuracy\0")
            .ok()?;
        let mut error = std::ptr::null_mut();
        let accuracy_level = if precise { 8 } else { 4 }; // GeoClue EXACT or CITY.
        let client = create(
            c"org.kazebrowser.Kaze".as_ptr(),
            accuracy_level,
            cancellable.0.as_ptr(),
            &mut error,
        );
        if !error.is_null() {
            g_error_free(error);
        }
        let client = NonNull::new(client)?;
        let location = get_location(client.as_ptr());
        let result = if location.is_null() {
            None
        } else {
            Some(Position {
                latitude: latitude(location),
                longitude: longitude(location),
                accuracy: accuracy(location),
                timestamp: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .map_or(0.0, |time| time.as_secs_f64() * 1000.0),
            })
        };
        g_object_unref(client.as_ptr());
        result.filter(|value| {
            (-90.0..=90.0).contains(&value.latitude)
                && (-180.0..=180.0).contains(&value.longitude)
                && value.accuracy.is_finite()
                && value.accuracy >= 0.0
        })
    }
}
