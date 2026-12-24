//! Validates the MOHAN ring catalog (acceptance scenario #19) and regenerates the traceability matrix.
//! Usage: validate-taxonomy [taxonomy/catalog.json] [--matrix docs/traceability-matrix.csv]
use std::collections::HashMap;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let matrix_idx = args.iter().position(|a| a == "--matrix");
    let matrix_out = matrix_idx.and_then(|i| args.get(i + 1)).cloned();
    let catalog_path = args
        .iter()
        .enumerate()
        .find(|(i, a)| !a.starts_with("--") && matrix_idx.map(|m| *i != m + 1).unwrap_or(true))
        .map(|(_, a)| a.clone())
        .unwrap_or_else(|| "taxonomy/catalog.json".into());

    let text = match std::fs::read_to_string(&catalog_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("FAIL: cannot read {catalog_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("FAIL: {catalog_path} is not valid JSON: {e}");
            return ExitCode::FAILURE;
        }
    };
    let (errors, rows) = mohan_core::validate_catalog(&value);
    if !errors.is_empty() {
        eprintln!("FAIL: {} taxonomy error(s)", errors.len());
        for e in &errors {
            eprintln!("  - {e}");
        }
        return ExitCode::FAILURE;
    }
    println!(
        "OK: 4 rings, 16 divisions, {} subdivisions (catalog {})",
        rows.len(),
        value.get("catalogVersion").and_then(|v| v.as_str()).unwrap_or("?")
    );

    if let Some(out) = matrix_out {
        // The hand-kept columns (owner, dependencies, status, evidence) stay as they are; only what the
        // catalogue decides is written again. A line the catalogue has not changed is kept exactly as it is.
        let mut kept: HashMap<String, (Vec<String>, String)> = HashMap::new();
        if let Ok(existing) = std::fs::read_to_string(&out) {
            for (n, line) in existing.lines().enumerate().skip(1).filter(|(_, l)| !l.is_empty()) {
                let cells = csv_cells(line);
                if cells.len() != COLUMNS {
                    eprintln!("FAIL: {out} line {} has {} cells, not {COLUMNS}; correct it by hand first (nothing was written)", n + 1, cells.len());
                    return ExitCode::FAILURE;
                }
                kept.insert(cells[0].clone(), (cells, line.to_string()));
            }
        }
        let mut lines = vec!["req_id,ring,division,subdivision,title,phase,owner,dependencies,status,acceptance_evidence".to_string()];
        for r in &rows {
            let id = format!("REQ-{}-001", r.subdivision);
            let fresh = [id.clone(), r.ring.to_string(), r.division.to_string(), r.subdivision.to_string(), r.title.to_string(), r.phase.to_string()];
            match kept.get(&id) {
                Some((cells, line)) if cells[..fresh.len()] == fresh => lines.push(line.clone()),
                other => {
                    let hand = other.map(|(cells, _)| cells[fresh.len()..].to_vec()).unwrap_or_else(|| vec!["TBD".into(), String::new(), "planned".into(), String::new()]);
                    lines.push(fresh.iter().chain(hand.iter()).map(|c| csv_cell(c)).collect::<Vec<_>>().join(","));
                }
            }
        }
        if let Err(e) = std::fs::write(&out, lines.join("\n") + "\n") {
            eprintln!("FAIL: cannot write {out}: {e}");
            return ExitCode::FAILURE;
        }
        println!("Wrote {} rows to {out} ({} existing rows' status preserved)", rows.len(), kept.len());
    }
    ExitCode::SUCCESS
}

/// Cells in one line of the traceability matrix.
const COLUMNS: usize = 10;

/// One CSV line as its cells: a quoted cell may hold commas, and a doubled quote inside it is one quote.
fn csv_cells(line: &str) -> Vec<String> {
    let (mut cells, mut cell, mut quoted) = (vec![], String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => cells.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
    }
    cells.push(cell);
    cells
}

/// One cell as CSV text, quoted only when it has to be.
fn csv_cell(cell: &str) -> String {
    if cell.contains([',', '"', '\n']) { format!("\"{}\"", cell.replace('"', "\"\"")) } else { cell.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_cells_keep_their_commas() {
        let line = r#"REQ-Adm4c-001,Adm,Adm4,Adm4c,"Stock ledger, batch/expiry control, FEFO, and reconciliation",2,TBD,Adm3a;Adm3c,partial,"receive, issue, count; a ""ledger"" per item""#;
        let cells = csv_cells(line);
        assert_eq!(cells.len(), COLUMNS);
        assert_eq!(cells[4], "Stock ledger, batch/expiry control, FEFO, and reconciliation");
        assert_eq!(cells[7], "Adm3a;Adm3c");
        assert_eq!(cells[9], r#"receive, issue, count; a "ledger" per item"#);
        // Written again, the line reads back the same.
        let again = cells.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(",");
        assert_eq!(csv_cells(&again), cells);
        assert_eq!(csv_cell("plain text; no comma"), "plain text; no comma");
    }
}
