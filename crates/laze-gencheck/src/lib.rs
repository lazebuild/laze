//! ```
//! use laze::link::{Call, CallError, Implementation, Sink, Values};
//!
//! include!(concat!(env!("OUT_DIR"), "/set.rs"));
//!
//! fn order(export: &dyn Implementation, o: shop::Order, out: &mut dyn Sink, reports: &mut dyn Values, call: &mut Call) -> Result<(), CallError> {
//!     let client = pages::PagesClient::new(export).unwrap();
//!     client.order(o, "TEN", out, reports, call)?;
//!     Ok(())
//! }
//! # fn main() {}
//! ```
//!
//! ```compile_fail,E0308
//! use laze::link::{Call, CallError, Implementation, Sink, Values};
//!
//! include!(concat!(env!("OUT_DIR"), "/set.rs"));
//!
//! fn order(export: &dyn Implementation, o: shop::Item, out: &mut dyn Sink, reports: &mut dyn Values, call: &mut Call) -> Result<(), CallError> {
//!     let client = pages::PagesClient::new(export).unwrap();
//!     client.order(o, "TEN", out, reports, call)?;
//!     Ok(())
//! }
//! # fn main() {}
//! ```

#![deny(warnings)]

use std::fmt::Write;

include!(concat!(env!("OUT_DIR"), "/all.rs"));

pub struct Root {
    pub schema: usize,
    pub name: &'static str,
    pub validate: fn(&[u8], u32) -> Result<(), laze::view::ValidateError>,
    pub walk: fn(&[u8], u32, &mut Out),
    pub copy: fn(&[u8], u32) -> (Vec<u8>, u32),
}

#[derive(Default)]
pub struct Out(pub String);

impl Out {
    pub fn n(&mut self, x: impl std::fmt::Display) {
        write!(self.0, "{x} ").unwrap();
    }

    pub fn s(&mut self, bytes: &[u8]) {
        self.0.push('"');
        for b in bytes {
            write!(self.0, "{b:02x}").unwrap();
        }
        self.0.push_str("\" ");
    }

    pub fn open(&mut self) {
        self.0.push_str("[ ");
    }

    pub fn close(&mut self) {
        self.0.push_str("] ");
    }
}
