//! claimd — claim & lease broker for agents.
//!
//! Named leases with TTLs give parallel OpenCode sessions and NanoClaw agents mutual
//! exclusion on shared resources (repos, branches, ports, stacks, devices, databases).

pub mod app;
pub mod config;
pub mod server;
pub mod store;
