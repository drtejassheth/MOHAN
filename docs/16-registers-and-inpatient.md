# Registers, papers, the inpatient chart, tax and deposits

## Registers

A register is one of the hospital's logbooks. All 57 work the same way: a list with search and
Open / Closed / All, **+ Add**, a form, a status, a history of every change, and for some a printed page.
Dates that fall due (a service, a licence renewal, an expiry) show as "In 5 d" or "Overdue", and everything
due within two weeks is listed on **My work → Due soon**.

Each register belongs to a section and is opened there. With these, every one of the 64 sections has working
screens.

| Where | Registers |
| --- | --- |
| Departments → Maintenance | Equipment, Service jobs, Steriliser loads, Sterile packs, Gas checks, Air and water, Generator log, Ambulances, Trips, Cleaning rounds, Waste register, Laundry, Kitchen checks, Power log, UPS checks, Critical areas, Earthing tests |
| Departments → Administration → Records | Medico-legal, Deaths, Record requests, Certificates, Consents |
| Departments → Administration → Safety | Incidents, Fire safety |
| 7 Billing → Insurance, Accounts | Claims; Expenses, Day closing |
| Stores → Purchasing | Vendors, Orders |
| IT and audit → Licences | Licences |
| 3 Queue and consult | Staff health, Infections, Hygiene audit, Teleconsults |
| 6 Ward and theatre | Deliveries, Antenatal, Day care |
| 4 Tests | Blood stock, Blood issues, Donors; Diet orders, Screening |
| Departments → Education | CME sessions, Competency, Residents, Teaching, Scenarios, Safety checks, Drills, Debriefs, Ethics reviews, Datasets, Study checks, Leaflets, Education plans, Sessions, Teach-back |

Who can use a register: the staff of its section. Doctors and nurses can also write the papers about their
patients, and any member of staff can report an incident.

What a register holds is described in one place (`crates/mohan-core/src/registers.rs`); the server and the
screens are made from that description.

## Papers (patient page → Papers)

Certificates (medical, fitness, sick leave, attendance, referral letter), consent forms, claims, diet orders
and other records about one patient. The patient's name, age, sex and number are filled in. **Save and
print** prints the paper on the letterhead with lines to sign on. Numbered papers get a number such as
`CERT-2612-00001`. A paper is never deleted: it is cancelled with a note and stays on record.

## Discharge summary (patient page → Papers)

Opening it gathers the stay: dates, ward and bed, allergies, problems, operations done, test results and the
last prescription. The doctor writes the course of the stay and how the patient was on leaving. A nurse or
doctor may save a draft; a doctor **finalises** it, which numbers and locks it. A doctor can reopen it with
a reason; it keeps its number.

## Nursing chart (patient page → Nursing)

For a patient on a ward or in emergency.

- **Medicines**: the medicines prescribed in this stay. **Given** records a dose in one press; **Held** and
  **Refused** need a reason. Other medicines can be added by name.
- **Intake, output**: each amount in millilitres, with totals and balance for each day.
- A wrong entry is **struck out** with a reason; it stays visible, crossed through.
- When the stay ends the chart can be read but not added to.

## Tax and deposits (7 Billing)

- **Tax (GST)**: each service in the price list has a tax percent, 0 unless changed (most treatment is
  exempt). Tax is charged on the amount after discount. With the hospital's GSTIN entered, the printed bill
  becomes a tax invoice and shows CGST and SGST. Medicines are billed at the price given at dispensing; tax is
  not worked out separately for them. Ask your accountant which services are taxed.
- **Deposit**: an advance taken on the patient's Bills tab, with its own receipt. Choose **DEPOSIT** when
  taking a payment to use it; what is left can be given back. The day's collection counts a deposit on the day
  it was taken, not again when it pays a bill.

## Not built

Use by several computers over a network (needs TLS), insurer or government-portal links (claims are tracked,
not sent), e-invoicing, stock tax by batch, bar-code medicine administration, and a patient-facing app.
