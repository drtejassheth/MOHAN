# One-step patient arrival (Med1a)

**Goal:** when a person arrives, staff enter what they know **once**; everything that follows from it happens
without being asked for again.

## What changed for the user

| Before | Now |
| --- | --- |
| Medical → Emergency → ED board → Register arrival | **+ New arrival** on the top bar, the command centre and the ED board |
| Register, then open the patient, then the Triage tab, then type the vitals | One form: who, why they came, first observations |
| Remember to mark medico-legal, tell records staff, tell the front office | Suggested and raised automatically (and shown before saving) |
| Start the code from the Code tab | A cardiac-arrest arrival starts the code clock and opens the code runner |
| Re-type pulse, weight, mechanism on the trauma and burns screens | Carried over from arrival |
| Find the Flow tab, pick yourself from a list, press Assign, press Start treatment | One button: **Take patient & start treatment** |
| Remember what is still to do | A pathway strip on every patient: done ✓, **Next:**, pending |

## What happens on "Register"

`POST /v1/ed/arrivals` (idempotent, one database transaction — a half-registered arrival cannot exist):

1. Provisional patient + UHID + ED episode. No given name → unidentified patient with a temporary alias.
2. Unidentified → task to the front office (Adm1a) to identify the patient and complete registration.
3. Medico-legal → flag + reason on the episode and an urgent task to Medical Records (Adm1b).
   The flag is *suggested* from the fixed trigger list (`MLC_TRIGGERS`) and the complaint text; the user can clear it.
4. If observations were entered: triage is recorded with the same rules as the triage screen, and the patient is
   placed in the red / yellow / green area.
5. Cardiac arrest (user may run codes, and did not untick it): the code clock starts and the patient moves to resuscitation.
6. Weight is kept on the episode for burn and fluid calculations.

The response lists what was done (`done: [...]`); the app shows it on the patient page.

## Safety rules that did not change

- **Nothing is decided silently.** The right-hand panel shows the protocol's triage suggestion and the exact list of
  actions *before* the user presses Register. The clinician can pick a different category (a reason is then required).
- **Missing is never assumed normal.** A stable medical patient is not auto-triaged: the source scale is
  trauma-specific, so the clinician must choose. If they do not, the arrival is rejected (`triage_category_required`)
  and nothing is saved.
- **Permissions are unchanged.** A registration clerk can register but cannot triage or start a code through this form (403).
- The older step-by-step endpoints (`/v1/ed/episodes`, `/triage`, `/v1/codes`) still work and share the same code.

## Where the code is

| Part | File |
| --- | --- |
| Medico-legal suggestion rule (+ tests) | `crates/mohan-core/src/clinical/arrival.rs` |
| Endpoint | `crates/mohan-api/src/modules/ed.rs` (`arrive`) |
| Database change (weight, medico-legal reason) | `crates/mohan-api/migrations/004_one_step_arrival.sql` |
| Server tests (4 scenarios) | `crates/mohan-api/tests/arrival.rs` |
| Arrival form, summary, pathway | `crates/mohan-desktop/src/med1/arrival.rs`, `episode.rs` (`NextSteps`) |

## Not done (deliberately)

- **Automatic doctor assignment.** There is no duty roster yet, so MOHAN cannot know who is on shift; the doctor
  takes the patient with one click instead.
- **Looking up returning patients.** Every arrival creates a provisional record; matching to an existing UHID
  needs the patient index (Adm1a), which is not built.
