use alloc::string::String;
#[cfg(feature = "compile")]
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::{self, Write};
use core::ops::Deref;

use crate::{Heap, GLOBAL};

/// The most bytes that a `Text` holds in place. With a length and a tag, a `Text` is 48 bytes.
const SHORT: usize = 46;

/// Text that the library makes, such as the message of an error. A `&'static str` takes no memory,
/// and neither does a text of up to 46 bytes.
///
/// ```
/// use laze::Text;
///
/// let id = 7;
/// assert_eq!(Text::from("no such book").as_str(), "no such book");
/// assert_eq!(Text::new(format_args!("no book {id}")).as_str(), "no book 7");
/// ```
#[derive(Clone)]
pub struct Text(Repr);

#[derive(Clone)]
enum Repr {
    Static(&'static str),
    Short(u8, [u8; SHORT]),
    Long(Vec<u8, Heap>),
    /// The label of a source. All its errors share one, since both can be large.
    #[cfg(feature = "compile")]
    Shared(Arc<str>),
}

impl Text {
    /// The text that `x` displays, on [`GLOBAL`] if it takes memory.
    pub fn new(x: impl fmt::Display) -> Text {
        Text::new_in(x, GLOBAL)
    }

    /// The text that `x` displays, on `heap` if it takes memory. If `heap` refuses, the text ends
    /// early.
    #[cold]
    pub fn new_in(x: impl fmt::Display, heap: Heap) -> Text {
        let mut w = Writer { heap, text: Repr::Short(0, [0; SHORT]) };
        // An error means that the heap refused.
        let _ = write!(w, "{x}");
        Text(w.text)
    }

    /// The text.
    pub fn as_str(&self) -> &str {
        let bytes = match &self.0 {
            Repr::Static(s) => return s,
            Repr::Short(n, b) => &b[..*n as usize],
            Repr::Long(b) => b,
            #[cfg(feature = "compile")]
            Repr::Shared(s) => return s,
        };
        core::str::from_utf8(bytes).expect("whole characters")
    }
}

struct Writer {
    heap: Heap,
    text: Repr,
}

impl Write for Writer {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if let Repr::Short(n, b) = &mut self.text {
            let at = *n as usize;
            if let Some(to) = b.get_mut(at..at + s.len()) {
                to.copy_from_slice(s.as_bytes());
                *n += s.len() as u8;
                return Ok(());
            }
            let mut long = Vec::new_in(self.heap);
            long.try_reserve(at + s.len()).map_err(|_| fmt::Error)?;
            long.extend_from_slice(&b[..at]);
            self.text = Repr::Long(long);
        }
        let Repr::Long(long) = &mut self.text else { unreachable!("a writer starts short") };
        long.try_reserve(s.len()).map_err(|_| fmt::Error)?;
        long.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl From<&'static str> for Text {
    fn from(s: &'static str) -> Text {
        Text(Repr::Static(s))
    }
}

#[cfg(feature = "compile")]
impl From<Arc<str>> for Text {
    fn from(s: Arc<str>) -> Text {
        Text(Repr::Shared(s))
    }
}

impl From<String> for Text {
    fn from(s: String) -> Text {
        Text::new(s)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_str().fmt(f)
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_str().fmt(f)
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Text) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Text {}

impl PartialOrd for Text {
    fn partial_cmp(&self, other: &Text) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Text {
    fn cmp(&self, other: &Text) -> core::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}
