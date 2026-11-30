// Bridge between MOHAN's Rust server (compiled to WebAssembly) and PGlite — PostgreSQL running in the
// browser, stored in IndexedDB. PGlite is served next to the app at /pglite/ (see scripts/build-space.sh).
let db = null;

// Every parameter is already PostgreSQL text input (like node-postgres / tokio-postgres text format):
// pass it through unchanged and let PostgreSQL infer its type from the statement.
const asText = new Proxy({}, { get: () => (x) => x });

export async function pgOpen(name) {
  const { PGlite } = await import(new URL("/pglite/index.js", location.href).href);
  db = await PGlite.create(`idb://${name}`);
}

export async function pgQuery(sql, params) {
  const r = await db.query(sql, params, { rowMode: "array", serializers: asText });
  return { rows: r.rows.map((x) => x[0]), affected: r.affectedRows ?? 0 };
}

export async function pgExec(sql) {
  await db.exec(sql);
}
