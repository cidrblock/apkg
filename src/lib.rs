//! `apkg`: build and publish Ansible execution environments and collections
//! to an OCI registry for the Automation Portal.
//!
//! The binary is a thin wrapper over [`cli`]; the modules are public so the
//! integration tests can drive the same code paths.

pub mod ade;
pub mod auth;
pub mod catalog;
pub mod cli;
pub mod collection;
pub mod config;
pub mod content;
pub mod detect;
pub mod doctor;
pub mod ee;
pub mod galaxy;
pub mod install;
pub mod inventory;
pub mod isolation;
pub mod manage;
pub mod oci;
pub mod platform;
pub mod report;
pub mod runner;
pub mod ui;
pub mod update;
pub mod workspace;
