//! Pide al sistema que no frene la app ni duerma el equipo mientras trabaja.
//!
//! macOS baja la prioridad de las apps con la ventana tapada («App Nap») y
//! el trabajo dentro del proceso tarda varias veces más.

#[cfg(target_os = "macos")]
mod system {
    use objc2::{rc::Retained, runtime::{NSObjectProtocol, ProtocolObject}};
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

    /// Mientras exista, la app trabaja a prioridad normal.
    pub struct Awake(Retained<ProtocolObject<dyn NSObjectProtocol>>);

    // SAFETY: el objeto solo se devuelve a `NSProcessInfo`, que admite
    // llamadas desde cualquier hilo.
    unsafe impl Send for Awake {}

    impl Awake {
        pub fn new() -> Self {
            let reason = NSString::from_str("Convirtiendo archivos");
            Self(NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiated, &reason))
        }
    }

    impl Drop for Awake {
        fn drop(&mut self) {
            // SAFETY: es el mismo objeto que dio `beginActivity` y se cierra una vez.
            unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    pub struct Awake;

    impl Awake {
        pub fn new() -> Self {
            Self
        }
    }
}

pub use system::Awake;
