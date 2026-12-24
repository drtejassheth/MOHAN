# Prescriptions, the hospital's details and printed pages

## Prescription writer

The prescription writer was brought over from RADHA (the same author's clinic program) and rewritten in
MOHAN's own Rust code. It is on the patient page, tab **Prescription**. Only a doctor can write one
(`Med2a:rx.write`); nurses and pharmacists can read it.

What comes along without typing again: the patient's allergies, the vitals the nurse took, the weight and
reason given at arrival, the tests ordered in this visit and the doctor's own registration details.

While writing:

- **Medicines** are searched by generic name and strength (about 20,000 compositions), with the doctor's own
  often-used medicines first. Each row has form, dose, timing (1-0-1, SOS…), food, duration and a note.
- **Diagnosis** can be typed freely and coded with WHO ICD-11.
- **Hints** appear for an allergy match, the same medicine twice, and two medicines of one group. They are
  for the doctor and the pharmacist and are never printed.
- **Templates** ("Viral fever") and **Repeat** start a prescription from an earlier one.

**Issue** gives the prescription its number and then, automatically: the vitals go to the chart, coded
diagnoses go to the problem list, and the prescription appears in the pharmacy's queue (5 Pharmacy). The
pharmacy gives each medicine from stock (which charges the bill) or marks it as bought outside. An issued
prescription cannot be edited; it can be cancelled with a reason and written again.

## Hospital details (IT and audit → Hospital)

Entered once, printed everywhere: name, address, tagline, phone, e-mail, website, timings, registration
number, GSTIN, drug licence number, a footer line, paper size (A4 or A5) and a logo.

## Printed pages

All on the hospital's letterhead: prescription, bill (a tax invoice when tax is charged), payment receipt,
deposit receipt, laboratory and imaging reports, payslip, discharge summary, certificates, consent forms and
other register papers. Wristband, queue token and sample label print on their own small sizes.
A demonstration copy marks its money pages "DEMONSTRATION".

## Data notices

- **ICD-11.** International Classification of Diseases, Eleventh Revision (ICD-11), Mortality and Morbidity
  Statistics. World Health Organization. Licensed CC BY-ND 3.0 IGO. Codes and titles are shown exactly as WHO
  publishes them (`crates/mohan-api/data/icd11.tsv`).
- **RxNorm.** Ingredient names and RxNorm IDs (`crates/mohan-api/data/rx-ingredients.tsv`). This product uses
  publicly available data courtesy of the U.S. National Library of Medicine (NLM), National Institutes of
  Health, Department of Health and Human Services; NLM is not responsible for the product and does not
  endorse or recommend this or any other product.
- **Compositions** (`crates/mohan-api/data/compositions.tsv`) come from RADHA: generic names and strengths
  only, no brand names, makers or prices. Matching Indian names to RxNorm names is MOHAN's own work, not
  RxNorm's.

The hints are an aid. They do not replace the doctor's judgement, and the lists are not complete.
