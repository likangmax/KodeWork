#![forbid(unsafe_code)]

//! Native application coordination, independent of command registration.

pub(crate) mod connect;
pub(crate) mod connection_supervisor;
mod credentials;
