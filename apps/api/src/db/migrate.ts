import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Db } from './db.js';

const MIGRATIONS_DIR = join(dirname(fileURLToPath(import.meta.url)), 'migrations');

/**
 * Forward-only migrations. Each file runs once inside a transaction; its checksum is recorded so an
 * edited, already-applied migration is detected instead of silently diverging.
 */
export async function migrate(db: Db, log: (m: string) => void = () => {}): Promise<string[]> {
  await db.exec(`CREATE TABLE IF NOT EXISTS schema_migration (
    name text PRIMARY KEY, checksum text NOT NULL, applied_at timestamptz NOT NULL DEFAULT now())`);
  const applied = new Map(
    (await db.query<{ name: string; checksum: string }>('SELECT name, checksum FROM schema_migration')).rows.map(r => [r.name, r.checksum]),
  );
  const files = readdirSync(MIGRATIONS_DIR).filter(f => f.endsWith('.sql')).sort();
  const ran: string[] = [];
  for (const f of files) {
    const sql = readFileSync(join(MIGRATIONS_DIR, f), 'utf8');
    const sum = createHash('sha256').update(sql).digest('hex');
    const prev = applied.get(f);
    if (prev) {
      if (prev !== sum) throw new Error(`Migration ${f} was modified after being applied (checksum mismatch)`);
      continue;
    }
    // exec() runs the script as one implicit transaction on both adapters when wrapped in BEGIN/COMMIT.
    try {
      await db.exec(`BEGIN;\n${sql}\nINSERT INTO schema_migration(name, checksum) VALUES ('${f}', '${sum}');\nCOMMIT;`);
    } catch (e) {
      await db.exec('ROLLBACK').catch(() => undefined);
      throw new Error(`Migration ${f} failed: ${(e as Error).message}`);
    }
    log(`applied ${f}`);
    ran.push(f);
  }
  return ran;
}
