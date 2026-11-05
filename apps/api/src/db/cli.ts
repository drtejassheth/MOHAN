import { openFromEnv } from './db.js';
import { migrate } from './migrate.js';
import { seedAll } from './seed.js';

const cmd = process.argv[2];
const db = await openFromEnv();
try {
  if (cmd === 'migrate' || cmd === 'seed') await migrate(db, m => console.log(`applied ${m}`));
  if (cmd === 'seed') { await seedAll(db); console.log('seeded synthetic data'); }
  if (!['migrate', 'seed'].includes(cmd ?? '')) { console.error('usage: cli.ts migrate|seed'); process.exitCode = 2; }
} finally {
  await db.close();
}
