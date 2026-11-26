//! The reference's `LegacyDBRegression`: every row of a Chainweb chain 9
//! database written by Pact 4 decodes through our SQLite backend, in each
//! system domain and in every user table whose name parses as the driver
//! parses it.
//!
//! The database is the reference's own fixture, which its driver downloads
//! to `pact-tests/legacy-db-regression/pact-v1-chain-9.sqlite` from
//! `https://raw.githubusercontent.com/kda-community/test-fixtures/refs/heads/main/pact-v1-chain-9.sqlite.xz`
//! (xz-compressed). The test is skipped when that file is absent.

#[cfg(test)]
mod tests {
  use kda_pact_db::{DefPactState, PactDb};
  use kda_pact_db_sqlite::{Pragmas, SqliteDb};
  use kda_pact_ir::Locations;
  use kda_pact_value::{DefPactId, KeySetName, ModuleName, NamespaceName, TableName};

  /// The driver's `parseUserTable`: `<module>_<table>`, split at the last
  /// underscore, each part a whole name.
  fn parse_user_table(s: &str) -> Option<TableName> {
    let (module, name) = s.rsplit_once('_')?;
    let ident = ModuleName::parse(name).filter(|m| m.namespace.is_none())?;
    Some(TableName {
      name: ident.name,
      module: ModuleName::parse(module)?,
    })
  }

  fn system_keys(conn: &rusqlite::Connection, table: &str) -> Vec<String> {
    let mut stmt = conn
      .prepare(&format!("SELECT DISTINCT rowkey FROM \"{table}\""))
      .unwrap();
    stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
  }

  #[test]
  fn every_row_of_every_domain_decodes() {
    let Some(tests) = kda_pact_conformance::pact_tests("legacy_db_regression") else {
      return;
    };
    let fixture = tests.join("legacy-db-regression/pact-v1-chain-9.sqlite");
    if !fixture.is_file() {
      eprintln!(
        "legacy_db_regression: skipped, {} is absent; download it as LegacyDBRegression.hs does",
        fixture.display()
      );
      return;
    }
    // Opening creates any system table the file lacks, so work on a copy.
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("pact-v1-chain-9.sqlite");
    std::fs::copy(&fixture, &path).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let mut db = SqliteDb::open(&path, Pragmas::Unchanged, Locations::Line).unwrap();
    let mut failures = Vec::new();
    let mut rows = 0usize;

    for k in system_keys(&conn, "SYS:KeySets") {
      rows += 1;
      let ok = KeySetName::parse(&k).is_some_and(|n| matches!(db.read_keyset(&n), Ok(Some(_))));
      if !ok {
        failures.push(format!("SYS:KeySets {k}"));
      }
    }
    for k in system_keys(&conn, "SYS:Pacts") {
      rows += 1;
      if !matches!(
        db.read_defpact(&DefPactId(k.as_str().into())),
        Ok(Some(DefPactState::Active(_) | DefPactState::Completed))
      ) {
        failures.push(format!("SYS:Pacts {k}"));
      }
    }
    for k in system_keys(&conn, "SYS:Modules") {
      rows += 1;
      let ok = ModuleName::parse(&k).is_some_and(|m| matches!(db.read_module(&m), Ok(Some(_))));
      if !ok {
        failures.push(format!("SYS:Modules {k}"));
      }
    }
    for k in system_keys(&conn, "SYS:Namespaces") {
      rows += 1;
      if !matches!(db.read_namespace(&NamespaceName(k.as_str().into())), Ok(Some(_))) {
        failures.push(format!("SYS:Namespaces {k}"));
      }
    }

    let tables: Vec<String> = {
      let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name <> 'sqlite_sequence'")
        .unwrap();
      stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    let mut user_tables = 0;
    for table in tables.iter().filter_map(|t| parse_user_table(t)) {
      user_tables += 1;
      for k in db.keys(&table).unwrap() {
        rows += 1;
        if !matches!(db.read_row(&table, &k), Ok(Some(_))) {
          failures.push(format!("{table:?} {k}"));
        }
      }
    }
    assert!(user_tables > 300, "{user_tables} user tables");
    assert!(rows > 500_000, "{rows} rows");
    assert!(
      failures.is_empty(),
      "{} of {rows} rows fail to decode:\n{}",
      failures.len(),
      failures.iter().take(50).cloned().collect::<Vec<_>>().join("\n")
    );
  }
}
