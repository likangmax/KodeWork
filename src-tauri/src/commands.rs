#![forbid(unsafe_code)]

//! Native command modules. The registered IPC names remain stable.

pub(crate) mod auth;
pub(crate) mod connection;
pub(crate) mod files;
pub(crate) mod host;
pub(crate) mod local_terminal;
pub(crate) mod network;
pub(crate) mod runtime;
pub(crate) mod settings;
pub(crate) mod terminal;
pub(crate) mod tunnel;
pub(crate) mod workspace;
