//! The indexer against sources without the network: recorded mainnet and
//! development blocks, branches built to order that reorganise, and an
//! in-process network on a host thread.

#[cfg(test)]
mod backend;
#[cfg(test)]
mod graphql;
#[cfg(test)]
mod http;
#[cfg(test)]
mod ingest;
#[cfg(test)]
mod queries;
#[cfg(test)]
mod rest;
#[cfg(test)]
mod support;
