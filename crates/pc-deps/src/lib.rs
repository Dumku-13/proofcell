//! What is known about a project's dependencies: published vulnerabilities from OSV, and a
//! software bill of materials. Nothing here reads the project; the caller gives the list,
//! and only package names and versions ever leave the machine.

mod osv;
mod sbom;

pub use osv::{Ecosystem, MAX_PACKAGES, OSV_API, Osv, PackageVersion};
pub use sbom::{Component, sbom};
