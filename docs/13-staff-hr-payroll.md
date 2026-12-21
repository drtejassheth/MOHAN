# Staff: HR and payroll

**Source studied:** [github.com/frappe/hrms](https://github.com/frappe/hrms) (Frappe HR, 21 Dec 2026). It is
GPL-3.0 licensed; MOHAN re-implements the *features* in its own Rust code and data model. No code is copied.

Everything is under **Hospital → Staff**. The area has ten tabs; each person sees the ones their role needs.

| Tab | Who sees it | What it holds |
| --- | --- | --- |
| **Me** | everyone | Check in / out, my record, leave left, joining or leaving steps, training ahead, my payslips (print), tax declaration, grievances, shortcuts to what I must decide |
| **People** | HR, accounts | Staff list and each person's record: joining and confirmation dates, designation, grade, bank details, history (promotion, transfer, confirmation…), documents with expiry, skills, leave corrections, leaving. Grievances |
| **Roster** | as before | Credentials and the weekly duty roster (unchanged) |
| **Leave** | everyone | Apply, my requests and balances. Supervisors and HR decide. HR: everyone's balances, enter leave for someone, give a year's leave, leave types, holidays, blocked dates |
| **Attendance** | everyone | Month sheet (one letter a day), ask for a correction or a shift change. HR: mark a day, decide requests, shift times |
| **Claims** | everyone | Expense claims (several lines), advances, travel requests. Supervisors and HR decide; accounts pay |
| **Payroll** | accounts | Monthly pay run and payslips. Set-up: salaries, one-off lines, pay parts, structures, rules, tax bands. Final settlements |
| **Hiring** | everyone (refer); HR runs it | Openings, applicants, interviews with a score, offers, and **Joined** |
| **Appraisal** | everyone | Review cycles, goals with weights, self and supervisor scores, feedback from colleagues |
| **Training** | everyone | Sessions, who came, results and scores, attendee ratings |

## Entered once, used everywhere

- **Roster → attendance.** A rostered shift gives the day its hours. Check in and out on **Me**; late arrival,
  early leaving, half days and overtime are worked out from the shift times.
- **Leave → attendance → pay.** Approved leave shows on the sheet (`L` paid, `U` unpaid). Holidays and weekly
  offs are filled in from the holiday list and the roster. The pay run reads the sheet: unpaid days reduce pay.
- **Claims and advances → pay.** An approved claim can be paid with the next salary. An advance is set against
  later claims; what is left can be recovered from pay.
- **Offer → staff record.** **Joined** on an accepted offer creates the person's login, staff number
  (`EMP-0001`…), record, salary at the offered basic, this year's leave (in proportion to the months left) and
  the joining steps, each sent to the section that does it (IT, occupational health, stores, education, accounts).
- **Leaving → settlement.** Recording a last day starts the leaving steps and lets accounts work out the final
  settlement: pay to the last day, unused earned leave, gratuity, less advances still out.
- **Leave years.** A year's leave is given the first time it is needed, with the carry-forward the leave type
  allows. HR can also give it to everyone at once (**Leave → Everyone → Give**).
- **Training and appraisal** results are kept on the person's record.

## Who can decide

- Every member of staff can use the self-service parts for themselves only.
- A request is decided by the person's **supervisor** (from the staff profile) or by **HR**. Nobody decides their
  own request.
- **HR office** = permission `Adm1c:hr.manage` (role *HR Officer*, demo user `hr.demo`).
- **Accounts** = permission `Adm2d:payroll.manage` (role *Accountant*, demo user `accounts.demo`). Only accounts
  see salaries and run payroll. System administrators do not get either permission.
- A pay run goes **draft → approved → paid**. Staff see a payslip only after approval. An approved run can be
  re-opened until it is paid.

## Attendance letters

`P` present · `D` on duty (also approved work travel) · `H` half day · `A` absent · `L` paid leave ·
`U` unpaid leave · `HL` half day + half paid leave · `HU` half day + half unpaid leave · `O` day off ·
`F` holiday · `N` past working day with no mark · `-` not on the staff that day · blank = day still to come.

A day with no mark (`N`) is **paid** unless accounts switch on *Unmarked = absent* in **Payroll → Set-up →
Rules**. Use that only where everyone checks in.

## Pay

- A person's pay is a monthly **basic** on a **structure** (a list of pay parts). Parts are earnings, deductions
  or the hospital's share; each is a fixed amount, a percentage of basic or a percentage of gross, with an
  optional ceiling and an optional gross-pay limit.
- Part months are paid in proportion to paid days. Worked-out amounts are rounded to whole rupees.
- **The rates supplied are examples only** (house rent 40 % of basic, conveyance ₹1,600, provident fund 12 % up to
  ₹1,800, ESI 0.75 % up to ₹21,000 gross, professional tax ₹200). Accounts must set the hospital's own.
- **No income tax is deducted until accounts enter the year's tax bands** and switch tax on. Staff declare
  exempt investments on **Me**; accounts verify them. Tax for the month = the year's tax ÷ 12.
- Gratuity (default: after 5 years, 15 days a year) and paid overtime (off by default) are set in **Rules**.

## Left out on purpose

Frappe HR's phone app, vehicle log, loans, flexible-benefit claims, cost centres and salary withholding.
They can be added later if the hospital needs them.

## For developers

- Rules with no database: `crates/mohan-core/src/hr.rs` (leave days, attendance marks, pay, tax, gratuity).
- Tables: `crates/mohan-api/migrations/016_hr.sql` (all named `hr_…`).
- Server: `crates/mohan-api/src/modules/hr_common.rs`, `hr_people.rs`, `hr_leave.rs`, `hr_pay.rs`,
  `hr_talent.rs`; routes under `/v1/hr/…`.
- Screens: `crates/mohan-desktop/src/hr.rs`, `hr_pay.rs`, `hr_talent.rs`; tabs are listed in `journey.rs`.
- Tests: `cargo test -p mohan-core hr` and `cargo test -p mohan-api --test hr`.
