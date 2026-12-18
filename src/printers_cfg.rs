//! Network printers and aliases, as edited on the management page.

use crate::config::{self, Config};
use crate::sites::user;
use anyhow::{Context, Result};
use std::{fs, path::Path};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

fn change(path: &Path, f: impl FnOnce(&Config, &mut DocumentMut) -> Result<()>) -> Result<()> {
    config::write_template(path)?;
    let cfg = Config::load(path)?;
    let mut doc: DocumentMut = fs::read_to_string(path)?
        .parse()
        .context("could not parse config")?;
    f(&cfg, &mut doc)?;
    let out = doc.to_string();
    let check: Config = toml::from_str(&out).context("the updated config would be invalid")?;
    check.validate()?;
    config::write_atomic(path, &out)
}

fn push(doc: &mut DocumentMut, key: &str, fields: [(&str, &str); 2]) -> Result<()> {
    // An empty inline array (`key = []`) cannot be extended with [[key]] tables.
    if doc
        .get(key)
        .and_then(Item::as_array)
        .is_some_and(|a| a.is_empty())
    {
        doc.remove(key);
    }
    let list = doc
        .entry(key)
        .or_insert(Item::ArrayOfTables(ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .with_context(|| format!("'{key}' must be written as [[{key}]] tables"))?;
    let mut t = Table::new();
    for (k, v) in fields {
        t[k] = toml_edit::value(v);
    }
    list.push(t);
    Ok(())
}

fn drop_named(doc: &mut DocumentMut, key: &str, name: &str) -> Result<()> {
    let list = doc.get_mut(key).and_then(Item::as_array_of_tables_mut);
    let Some(list) = list else {
        return Err(user("printer_not_found", name, format!("{name} not found")));
    };
    let before = list.len();
    list.retain(|t| t.get("name").and_then(Item::as_str) != Some(name));
    if list.len() == before {
        return Err(user("printer_not_found", name, format!("{name} not found")));
    }
    Ok(())
}

fn check_name(cfg: &Config, name: &str) -> Result<()> {
    if name.is_empty() || name.starts_with("tcp://") {
        return Err(user("name_invalid", "", "Enter a name"));
    }
    if cfg.aliases.iter().any(|a| a.name == name)
        || cfg.network_printers.iter().any(|p| p.name == name)
    {
        return Err(user("name_exists", name, format!("{name} is already used")));
    }
    Ok(())
}

/// "192.168.1.50" -> "192.168.1.50:9100"
pub fn normalize_address(input: &str) -> Result<String> {
    let input = input.trim();
    let addr = if input.contains(':') {
        input.to_string()
    } else {
        format!("{input}:9100")
    };
    if !crate::printing::valid_tcp_address(&addr) {
        return Err(user(
            "printer_address",
            input,
            format!("'{input}' is not a valid printer address"),
        ));
    }
    Ok(addr)
}

pub fn add_network(path: &Path, name: &str, address: &str) -> Result<()> {
    let (name, address) = (name.trim(), normalize_address(address)?);
    change(path, |cfg, doc| {
        check_name(cfg, name)?;
        push(
            doc,
            "network_printers",
            [("name", name), ("address", &address)],
        )
    })
}

pub fn remove_network(path: &Path, name: &str) -> Result<()> {
    change(path, |cfg, doc| {
        if let Some(a) = cfg.aliases.iter().find(|a| a.printer == name) {
            return Err(user(
                "printer_in_use",
                &a.name,
                format!("the alias {} uses this printer", a.name),
            ));
        }
        drop_named(doc, "network_printers", name)
    })
}

/// Creates the alias, or points an existing one to another printer.
pub fn set_alias(path: &Path, name: &str, printer: &str) -> Result<()> {
    let name = name.trim();
    change(path, |cfg, doc| {
        if printer.is_empty() || cfg.aliases.iter().any(|a| a.name == printer) {
            return Err(user("printer_not_found", printer, "Choose a printer"));
        }
        if cfg.aliases.iter().any(|a| a.name == name) {
            drop_named(doc, "aliases", name)?;
        } else {
            check_name(cfg, name)?;
        }
        push(doc, "aliases", [("name", name), ("printer", printer)])
    })
}

pub fn remove_alias(path: &Path, name: &str) -> Result<()> {
    change(path, |_, doc| drop_named(doc, "aliases", name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_printers_and_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        add_network(&path, "Depo", "192.168.1.50").unwrap();
        assert_eq!(
            Config::load(&path).unwrap().network_printers[0].address,
            "192.168.1.50:9100"
        );
        assert!(add_network(&path, "Depo", "10.0.0.1").is_err());
        assert!(add_network(&path, "Kotu", "a b:x").is_err());

        set_alias(&path, "etiket", "Depo").unwrap();
        assert_eq!(Config::load(&path).unwrap().resolve_alias("etiket"), "Depo");
        set_alias(&path, "etiket", "Zebra").unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!(
            (cfg.aliases.len(), cfg.resolve_alias("etiket")),
            (1, "Zebra")
        );
        assert!(
            set_alias(&path, "Depo", "Zebra").is_err(),
            "name of a network printer"
        );
        assert!(
            set_alias(&path, "fis", "etiket").is_err(),
            "alias of an alias"
        );

        set_alias(&path, "fis", "Depo").unwrap();
        assert!(
            remove_network(&path, "Depo").is_err(),
            "still used by an alias"
        );
        remove_alias(&path, "fis").unwrap();
        remove_network(&path, "Depo").unwrap();
        remove_alias(&path, "etiket").unwrap();
        add_network(&path, "Depo", "printer.local:9101").unwrap();
    }
}
