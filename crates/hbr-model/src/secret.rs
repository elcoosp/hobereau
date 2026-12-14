//! The [`Secret`] credential wrapper (HM-79 A1): a value that cannot leak
//! through formatting or serialization, and whose bytes are zeroized when
//! the wrapper drops.

use hbr_events::{EventsError, Redactor};
use zeroize::Zeroize;

/// A credential value that cannot leak: no [`Display`](std::fmt::Display),
/// no [`Debug`](std::fmt::Debug), no `Serialize`, and the wrapped value is
/// zeroized when the wrapper drops (HM-79 scope: "`Secret<T>` without
/// Display, Debug or Serialize that reveals a value; zeroize on drop").
///
/// The only read of the value is the explicit [`Secret::expose`] — every
/// use of a secret is visible in review as a call site, never as an
/// incidental `format!` or `{:?}`.
///
/// # Compile-fail contract (HM-79 A1)
///
/// "`Secret<T>` has no Display, Debug or Serialize that reveals its value
/// (compile-fail test)." — the wrapper implements none of the three, so
/// every revealing use fails to compile:
///
/// ```compile_fail
/// // `Display` is not implemented: `format!` cannot reveal the value.
/// let secret = hbr_model::Secret::new(String::from("hunter2"));
/// let _ = format!("{secret}");
/// ```
///
/// ```compile_fail
/// // `Debug` is not implemented: `{:?}` cannot reveal the value.
/// let secret = hbr_model::Secret::new(String::from("hunter2"));
/// let _ = format!("{secret:?}");
/// ```
///
/// ```compile_fail
/// // `Serialize` is not implemented: serde cannot reveal the value.
/// let secret = hbr_model::Secret::new(String::from("hunter2"));
/// let _ = serde_json::to_string(&secret).unwrap_or_default();
/// ```
pub struct Secret<T: Zeroize> {
    value: T,
}

impl<T: Zeroize> Secret<T> {
    /// Wraps `value` as a secret.
    #[must_use]
    pub fn new(value: T) -> Self {
        Secret { value }
    }

    /// The explicit reveal: the only read of the wrapped value. Every
    /// call site is a deliberate, reviewable exposure — the value still
    /// never formats, debug-prints or serializes.
    #[must_use]
    pub fn expose(&self) -> &T {
        &self.value
    }
}

impl<T: Zeroize + AsRef<str>> Secret<T> {
    /// Registers this secret — and its base64, hex and url-encoded forms
    /// — with `redactor` (HM-79 A2): the guarded path from a credential
    /// to the redactor. The raw value passes nowhere else, and the
    /// registration is the only place the redactor learns of it.
    ///
    /// # Errors
    ///
    /// [`EventsError::RedactorInvalid`] (`HBR-1106`) when the value is
    /// the empty string.
    pub fn register_with_redactor(&self, redactor: &mut Redactor) -> Result<(), EventsError> {
        redactor.register_with_forms(self.expose().as_ref())
    }
}

impl<T: Zeroize> Drop for Secret<T> {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    /// A test value that records its own zeroization: `Secret`'s Drop
    /// contract calls [`Zeroize::zeroize`], and the shared flag proves it
    /// ran before the value was freed.
    struct Flagged {
        bytes: Vec<u8>,
        flag: Rc<Cell<bool>>,
    }

    impl Zeroize for Flagged {
        fn zeroize(&mut self) {
            self.bytes.zeroize();
            self.flag.set(true);
        }
    }

    /// The drop contract: a dropped secret is zeroized, not just freed.
    #[test]
    fn dropping_a_secret_zeroizes_the_value() {
        let flag = Rc::new(Cell::new(false));
        let secret = Secret::new(Flagged {
            bytes: vec![0xAA; 32],
            flag: Rc::clone(&flag),
        });
        drop(secret);
        assert!(flag.get(), "the zeroize contract ran on drop");
    }

    /// The only read of the value is the explicit reveal.
    #[test]
    fn expose_returns_the_wrapped_value() {
        let secret = Secret::new(vec![1_u8, 2, 3]);
        assert_eq!(secret.expose(), &[1_u8, 2, 3]);
    }
}
