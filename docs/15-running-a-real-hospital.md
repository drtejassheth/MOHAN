# Running a real hospital on MOHAN

MOHAN opens as a **demonstration** with made-up patients and no password. To keep real patients' records, set
up the hospital once. After that the hospital's records are behind passwords and the demonstration is kept
apart as a training copy.

## Read this first

- MOHAN has **not been clinically validated or certified** by any authority. Its clinical rules, hints and
  default wordings must be checked by the hospital's own doctors before use on patients.
- The certificate and consent wordings are plain-English defaults. Have the hospital's own adviser check them.
- **One computer.** The installed app keeps its server and database on the computer it is installed on.
  Use by several computers over a network needs an encrypted connection (TLS) and is **not built yet**.
  Do not open the server's port to a network.
- The installers are not code-signed yet.

## Set-up (once)

In the demonstration, press **Set up hospital** in the top banner. Give the hospital's name, a short code
(2–8 capitals, used in patient numbers), address and phone, and the owner's name, username and password.

- The password needs 8 or more characters with a letter and a digit, and cannot contain the username.
- The owner gets the role **Owner / administrator** (everything). The seven starter services of the price
  list are added; change them under 7 Billing → Prices.
- Set-up can be done once. On a server that others can reach, start it with `MOHAN_SETUP_KEY` set; the wizard
  then asks for that key.
- The browser copy (Hugging Face) is a demonstration only and never offers set-up.

After set-up the app opens on the sign-in screen of the new hospital. The yellow banner is gone.

## People and passwords (IT and audit → Access)

- **+ User**: username, name, role and a first password (**Suggest** makes one). The first password is shown
  once to pass on; the person must choose their own at first sign-in.
- **Password** on a row sets a new first password when someone forgets theirs. It also unlocks the account
  and signs it out everywhere.
- Each person changes their own password from their name in the top bar → **Password**.
- Five wrong passwords in a row lock the account. An administrator unlocks it by setting a new first
  password (**Password** on the row).
- Only an owner can make another owner or set an owner's password.

Roles added for the registers: Maintenance / biomedical, Quality and safety, Training and education,
Insurance desk, Dietitian / kitchen. The demonstration has an account for each.

## The demonstration as a training copy

Once a real hospital exists the demonstration is **closed**. The owner can open it again for training
(IT and audit → Hospital → Training copy). Its patients are made up, it shows the banner, and nothing in it
touches the hospital's records.

## Backup and restore (IT and audit → Backup, installed app only)

- A backup is made **every day** automatically while the app is running; the last 14 daily ones are kept
  (backups made by hand are never removed).
  **Back up now** makes one at once.
- **Second copy**: choose a folder on another disk (a USB drive, a synced folder). Every backup is copied
  there too. A backup that stays on the same disk does not protect against that disk failing.
- **Restore**: choose a backup and confirm, then close and open MOHAN. Before the old data is replaced, a
  backup of the present data is made (`before-restore-…`), and the chosen backup is first loaded into a spare
  database; if that fails, the present data stays as it was. The result is shown on the Backup screen.
- The screen warns when there has been no backup for a day and a half.

Backups hold patients' records. Keep the second-copy folder as safe as the computer itself.
