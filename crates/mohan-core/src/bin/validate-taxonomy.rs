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
        // Preserve hand-maintained columns (owner, dependencies, status, evidence) from an existing matrix;
        // only the catalogue-derived columns are regenerated. The last four columns never contain commas
        // inside quotes in practice, so they are taken from the end of each line.
        let mut kept: HashMap<String, Vec<String>> = HashMap::new();
        if let Ok(existing) = std::fs::read_to_string(&out) {
            for line in existing.lines().skip(1).filter(|l| !l.is_empty()) {
                let cells: Vec<&str> = line.split(',').collect();
                if cells.len() >= 4 {
                    kept.insert(cells[0].to_string(), cells[cells.len() - 4..].iter().map(|s| s.to_string()).collect());
                }
            }
        }
        let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let mut lines = vec!["req_id,ring,division,subdivision,title,phase,owner,dependencies,status,acceptance_evidence".to_string()];
        for r in &rows {
            let id = format!("REQ-{}-001", r.subdivision);
            let k = kept.get(&id).cloned().unwrap_or_else(|| vec!["TBD".into(), String::new(), "planned".into(), String::new()]);
            lines.push(format!("{id},{},{},{},{},{},{},{},{},{}", r.ring, r.division, r.subdivision, esc(&r.title), r.phase, k[0], k[1], k[2], k[3]));
        }
        if let Err(e) = std::fs::write(&out, lines.join("\n") + "\n") {
            eprintln!("FAIL: cannot write {out}: {e}");
            return ExitCode::FAILURE;
        }
        println!("Wrote {} rows to {out} ({} existing rows' status preserved)", rows.len(), kept.len());
    }
    ExitCode::SUCCESS
}
