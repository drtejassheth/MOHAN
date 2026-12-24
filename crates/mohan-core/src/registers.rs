//! Registers: the logbooks a hospital keeps — equipment and its servicing, steriliser loads, gas checks,
//! the waste register, incidents, insurance claims, certificates, consents, deliveries, blood stock, training…
//!
//! Each register is described once here (its section, its fields, its statuses, what date makes an entry "due",
//! whether an entry belongs to a patient, and how it prints). The server keeps the entries and the screens are
//! drawn from the description, so every register works the same way: add, find, change status, print.
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// One line.
    Text,
    /// Several lines.
    Long,
    Number,
    /// A day, YYYY-MM-DD.
    Date,
    Choice(&'static [&'static str]),
    Check,
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub required: bool,
    /// Shown as a column in the list.
    pub list: bool,
}

const fn f(key: &'static str, label: &'static str, kind: Kind) -> Field {
    Field { key, label, kind, required: false, list: false }
}
impl Field {
    const fn req(mut self) -> Field {
        self.required = true;
        self
    }
    const fn col(mut self) -> Field {
        self.list = true;
        self
    }
}
const fn text(key: &'static str, label: &'static str) -> Field {
    f(key, label, Kind::Text)
}
const fn long(key: &'static str, label: &'static str) -> Field {
    f(key, label, Kind::Long)
}
const fn num(key: &'static str, label: &'static str) -> Field {
    f(key, label, Kind::Number)
}
const fn date(key: &'static str, label: &'static str) -> Field {
    f(key, label, Kind::Date)
}
const fn pick(key: &'static str, label: &'static str, options: &'static [&'static str]) -> Field {
    f(key, label, Kind::Choice(options))
}
const fn tick(key: &'static str, label: &'static str) -> Field {
    f(key, label, Kind::Check)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link {
    /// Not about a patient.
    No,
    /// May name a patient.
    Optional,
    /// Always about one patient.
    Required,
}

/// How an entry prints on the hospital's letterhead.
#[derive(Clone, Copy, Debug)]
pub struct Print {
    pub title: &'static str,
    /// The field whose value picks the wording (and replaces the title), if the register has several kinds.
    pub by: Option<&'static str>,
    /// (value of `by`, wording). `{key}` is replaced by that field; `{patient}`, `{age}`, `{sex}`, `{uhid}`,
    /// `{address}`, `{today}`, `{number}`, `{hospital}` are also known. With no wording the fields print as a table.
    pub texts: &'static [(&'static str, &'static str)],
    /// Signature lines at the foot.
    pub sign: &'static [&'static str],
}

#[derive(Clone, Copy, Debug)]
pub struct Register {
    pub code: &'static str,
    /// The section that keeps it (its people may see and work it).
    pub section: &'static str,
    pub name: &'static str,
    pub help: &'static str,
    /// The first field names the entry in lists.
    pub fields: &'static [Field],
    /// The first status is the one a new entry starts in.
    pub statuses: &'static [&'static str],
    /// Statuses that mean finished (hidden from the open list).
    pub closed: &'static [&'static str],
    /// Date fields that say when something is next due; the earliest counts.
    pub due: &'static [&'static str],
    pub patient: Link,
    /// Numbered entries: "INC" gives INC-2612-00001.
    pub prefix: Option<&'static str>,
    pub print: Option<Print>,
    /// A permission that also lets someone see and add entries (besides the section's own people).
    pub also: Option<&'static str>,
}

const CHECK: &[&str] = &["OK", "Action needed", "Fixed"];
const CHECK_CLOSED: &[&str] = &["OK", "Fixed"];
const PLAN: &[&str] = &["Planned", "Held", "Cancelled"];
const PLAN_CLOSED: &[&str] = &["Held", "Cancelled"];
const OPEN_DONE: &[&str] = &["Open", "Done"];
const DONE: &[&str] = &["Done"];
const RECORDED: &[&str] = &["Recorded"];
const PASS_FAIL: &[&str] = &["Pass", "Fail"];
const GROUPS: &[&str] = &["A+", "A-", "B+", "B-", "AB+", "AB-", "O+", "O-"];
const COMPONENTS: &[&str] = &["Whole blood", "Packed red cells", "Fresh frozen plasma", "Platelets", "Cryoprecipitate"];
const CHART: Option<&str> = Some("Med2a:chart.write");
const ANY_STAFF: Option<&str> = Some("Adm3c:task.create");

const fn reg(code: &'static str, section: &'static str, name: &'static str, help: &'static str, fields: &'static [Field], statuses: &'static [&'static str], closed: &'static [&'static str]) -> Register {
    Register { code, section, name, help, fields, statuses, closed, due: &[], patient: Link::No, prefix: None, print: None, also: None }
}
impl Register {
    const fn due(mut self, keys: &'static [&'static str]) -> Register {
        self.due = keys;
        self
    }
    const fn patient(mut self, link: Link) -> Register {
        self.patient = link;
        self
    }
    const fn numbered(mut self, prefix: &'static str) -> Register {
        self.prefix = Some(prefix);
        self
    }
    const fn prints(mut self, print: Print) -> Register {
        self.print = Some(print);
        self
    }
    const fn also(mut self, permission: Option<&'static str>) -> Register {
        self.also = permission;
        self
    }
}

const fn sheet(title: &'static str) -> Print {
    Print { title, by: None, texts: &[], sign: &["Signature"] }
}

const CERT_TEXTS: &[(&str, &str)] = &[
    ("Medical certificate", "This is to certify that {patient}, {age}, {sex} (patient number {uhid}), resident of {address}, was examined at this hospital and is under my treatment for {diagnosis}.\n\nRest is advised from {from} to {to}.\n\n{advice}"),
    ("Fitness certificate", "This is to certify that {patient}, {age}, {sex} (patient number {uhid}) was examined by me on {today}. On the basis of this examination the person named is fit to resume duties from {from}.\n\n{advice}"),
    ("Sick leave", "This is to certify that {patient}, {age}, {sex} (patient number {uhid}) is suffering from {diagnosis} and needs leave from work or study from {from} to {to}.\n\n{advice}"),
    ("Attendance", "This is to certify that {patient}, {age}, {sex} (patient number {uhid}) attended this hospital on {from}.\n\n{advice}"),
    ("Referral letter", "Dear Doctor,\n\nI am referring {patient}, {age}, {sex} (patient number {uhid}) for your opinion and further care.\n\nDiagnosis: {diagnosis}\n\n{advice}\n\nThank you for seeing this patient."),
];

const CONSENT_TEXTS: &[(&str, &str)] = &[
    ("General consent", "I, {signer}, {relation} of the patient {patient} ({age}, {sex}, patient number {uhid}), agree to examination, tests and treatment at {hospital} as advised by the treating doctors.\n\nThe nature of the illness and the plan of care have been explained to me in {language}, a language I understand. I have been able to ask questions and they were answered.\n\nI understand that I may refuse or withdraw this consent at any time."),
    ("Procedure or surgery", "I, {signer}, {relation} of the patient {patient} ({age}, {sex}, patient number {uhid}), agree to the following procedure being done by Dr {doctor} and the team: {procedure}.\n\nThe reason for the procedure, how it is done, its expected benefits, its common and serious risks, the other choices available and what may happen without it have been explained to me in {language}, a language I understand. I have been able to ask questions and they were answered.\n\nI agree to any further step that the doctors find necessary during the procedure to protect life or health. I understand that no promise has been made about the result."),
    ("Anaesthesia", "I, {signer}, {relation} of the patient {patient} ({age}, {sex}, patient number {uhid}), agree to anaesthesia being given for: {procedure}.\n\nThe kind of anaesthesia, its common and serious risks and the other choices have been explained to me in {language}, a language I understand. I have told the doctors about previous illnesses, medicines, allergies and earlier problems with anaesthesia."),
    ("Blood transfusion", "I, {signer}, {relation} of the patient {patient} ({age}, {sex}, patient number {uhid}), agree to the transfusion of blood or blood components as advised.\n\nThe reason for the transfusion, its benefits, its risks (including fever, allergy and, rarely, infection or a serious reaction) and the other choices have been explained to me in {language}, a language I understand."),
    ("High risk", "I, {signer}, {relation} of the patient {patient} ({age}, {sex}, patient number {uhid}), have been told by Dr {doctor} that the patient's condition is serious and that the following carries a high risk to life: {procedure}.\n\nThis has been explained to me in {language}, a language I understand, and I agree to the treatment going ahead."),
    ("Leaving against advice", "I, {signer}, {relation} of the patient {patient} ({age}, {sex}, patient number {uhid}), am taking the patient away from {hospital} against the advice of the treating doctors.\n\nThe risks of leaving now have been explained to me in {language}, a language I understand. I take responsibility for this decision. The hospital and its staff are not responsible for what follows from it."),
    ("HIV test", "I, {signer}, {relation} of the patient {patient} ({age}, {sex}, patient number {uhid}), agree to a test for HIV.\n\nI have been counselled before the test in {language}, a language I understand. I understand that the result is confidential and that I will be counselled again when it is given."),
];

/// Every register, in the order the sections list them.
pub const REGISTERS: &[Register] = &[
    // ---------------- Maintenance: Biomedical ----------------
    reg("equipment", "Mnt1a", "Equipment", "Every machine the hospital owns, where it is and when its next service or calibration is due.",
        &[text("name", "Equipment").req().col(), text("make", "Make / model"), text("serial", "Serial no.").col(), text("location", "Location").col(), date("bought", "Bought on"),
          date("warranty", "Warranty till"), text("amc", "AMC vendor"), date("amcTill", "AMC till"), date("nextService", "Next service").col(), date("nextCalibration", "Next calibration"), long("notes", "Notes")],
        &["In use", "Under repair", "Condemned"], &["Condemned"]).due(&["nextService", "nextCalibration", "amcTill"]),
    reg("service-job", "Mnt1b", "Service jobs", "Breakdowns and planned servicing: who reported, who repaired, what it cost.",
        &[text("equipment", "Equipment").req().col(), pick("kind", "Kind", &["Breakdown", "Preventive", "Calibration", "Installation"]).col(), long("problem", "Problem"), date("reported", "Reported on").col(),
          text("engineer", "Engineer / vendor"), long("work", "Work done"), num("cost", "Cost (₹)"), date("doneOn", "Done on")],
        &["Open", "In progress", "Done"], DONE).numbered("SRV").prints(sheet("Service report")),
    reg("cssd-load", "Mnt1c", "Steriliser loads", "Each steriliser cycle, its indicators and whether the load was released.",
        &[text("load", "Load no.").req().col(), date("date", "Date").req().col(), text("steriliser", "Steriliser"), pick("cycle", "Cycle", &["Steam 121 °C", "Steam 134 °C", "Ethylene oxide", "Plasma", "Chemical"]).col(),
          long("items", "Items"), pick("chemical", "Chemical indicator", PASS_FAIL), pick("biological", "Biological indicator", &["Pass", "Fail", "Not done"]), text("operator", "Operator")],
        &["Running", "Released", "Rejected"], &["Released", "Rejected"]),
    reg("sterile-pack", "Mnt1d", "Sterile packs", "Where each sterile pack went and when it expires.",
        &[text("pack", "Pack").req().col(), text("load", "Load no.").col(), date("sterilised", "Sterilised on"), date("expires", "Expires").col(), text("issuedTo", "Issued to").col()],
        &["In store", "Issued", "Used", "Expired", "Recalled"], &["Used", "Expired", "Recalled"]).due(&["expires"]).patient(Link::Optional),
    // ---------------- Maintenance: Mechanical ----------------
    reg("gas-check", "Mnt2a", "Gas checks", "Daily check of oxygen and other medical gases: pressure, cylinders, leaks.",
        &[date("date", "Date").req().col(), pick("source", "Source", &["Oxygen manifold", "Liquid oxygen tank", "Oxygen plant", "Nitrous oxide", "Medical air", "Vacuum"]).req().col(), text("pressure", "Pressure / level").col(),
          num("full", "Full cylinders").col(), num("empty", "Empty cylinders"), tick("leak", "Leak found"), text("by", "Checked by"), long("remarks", "Remarks")],
        CHECK, CHECK_CLOSED),
    reg("air-water", "Mnt2b", "Air, water", "Theatre air, RO plant, tanks and drinking water: checks, cleaning and tests.",
        &[date("date", "Date").req().col(), pick("system", "System", &["Theatre air (AHU)", "RO plant", "Water tank", "Drinking water", "Dialysis water", "Hot water"]).req().col(), text("check", "Check").col(),
          text("reading", "Reading"), date("next", "Next due").col(), long("remarks", "Remarks")],
        CHECK, CHECK_CLOSED).due(&["next"]),
    reg("generator-run", "Mnt2c", "Generator log", "Every run of the generator: test or power cut, fuel left, faults.",
        &[date("date", "Date").req().col(), text("generator", "Generator").col(), pick("run", "Run", &["Test", "Power cut"]).col(), text("start", "Start time"), num("minutes", "Minutes").col(),
          num("fuel", "Fuel left (L)").col(), long("fault", "Fault"), date("nextService", "Next service")],
        CHECK, CHECK_CLOSED).due(&["nextService"]),
    reg("ambulance", "Mnt2d", "Ambulances", "Each vehicle and when its papers and service fall due.",
        &[text("vehicle", "Vehicle no.").req().col(), pick("kind", "Kind", &["Basic life support", "Advanced life support", "Patient transport", "Hearse"]).col(), text("driver", "Driver"), text("phone", "Driver phone").col(),
          date("insurance", "Insurance till").col(), date("fitness", "Fitness till"), date("puc", "PUC till"), date("nextService", "Next service"), long("notes", "Notes")],
        &["On road", "Off road"], &[]).due(&["insurance", "fitness", "puc", "nextService"]),
    reg("ambulance-trip", "Mnt2d", "Trips", "Each ambulance trip: where, how far, for whom.",
        &[date("date", "Date").req().col(), text("vehicle", "Vehicle").req().col(), text("driver", "Driver"), text("from", "From").col(), text("to", "To").col(), num("km", "Km").col(), num("charge", "Charge (₹)"), long("remarks", "Remarks")],
        &["Booked", "Out", "Back", "Cancelled"], &["Back", "Cancelled"]).patient(Link::Optional),
    // ---------------- Maintenance: Facilities ----------------
    reg("cleaning", "Mnt3a", "Cleaning rounds", "Cleaning done in each area and who checked it.",
        &[date("date", "Date").req().col(), text("area", "Area").req().col(), pick("shift", "Shift", &["Morning", "Evening", "Night"]).col(), pick("kind", "Kind", &["Routine", "Terminal", "Spill", "Deep clean"]).col(),
          text("by", "Done by"), text("checkedBy", "Checked by"), long("remarks", "Remarks")],
        &["Done", "Redo"], DONE),
    reg("waste-log", "Mnt3b", "Waste register", "The daily biomedical waste record: weight by colour bag and who collected it.",
        &[date("date", "Date").req().col(), num("yellow", "Yellow (kg)").col(), num("red", "Red (kg)").col(), num("white", "White / sharps (kg)").col(), num("blue", "Blue (kg)").col(), num("general", "General (kg)"),
          text("collector", "Handed to").col(), text("receipt", "Receipt no."), long("remarks", "Remarks")],
        RECORDED, RECORDED).prints(sheet("Biomedical waste record")),
    reg("laundry", "Mnt3c", "Laundry", "Linen sent and received, by ward.",
        &[date("date", "Date").req().col(), text("area", "Ward / area").req().col(), num("soiled", "Soiled sent").col(), num("infected", "Infected sent").col(), num("received", "Clean received").col(), num("short", "Short"), long("remarks", "Remarks")],
        &["Sent", "Received"], &["Received"]),
    reg("kitchen-check", "Mnt3d", "Kitchen checks", "Hygiene rounds, fridge temperatures, food samples, pest control and food handlers' health checks.",
        &[date("date", "Date").req().col(), pick("check", "Check", &["Hygiene round", "Fridge temperature", "Food sample kept", "Pest control", "Food handler health check", "Water test"]).req().col(), text("reading", "Reading").col(),
          text("by", "Done by"), date("next", "Next due").col(), long("remarks", "Remarks")],
        CHECK, CHECK_CLOSED).due(&["next"]),
    // ---------------- Maintenance: Electrical ----------------
    reg("power-log", "Mnt4a", "Power log", "Power cuts, voltage problems, panel checks and meter readings.",
        &[date("date", "Date").req().col(), pick("event", "Event", &["Power cut", "Voltage problem", "Panel check", "Meter reading", "Transformer check"]).req().col(), text("from", "From (time)"), num("minutes", "Minutes").col(),
          text("reading", "Reading").col(), long("action", "Action taken")],
        CHECK, CHECK_CLOSED),
    reg("ups-check", "Mnt4b", "UPS checks", "Each UPS: load, battery backup and when the next check is due.",
        &[date("date", "Date").req().col(), text("ups", "UPS / location").req().col(), num("load", "Load (%)").col(), num("backup", "Backup (min)").col(), date("battery", "Battery replaced on"), date("next", "Next check").col(), long("remarks", "Remarks")],
        CHECK, CHECK_CLOSED).due(&["next"]),
    reg("critical-check", "Mnt4c", "Critical areas", "Electrical safety in theatres, ICU and other critical areas.",
        &[date("date", "Date").req().col(), pick("area", "Area", &["Theatre", "ICU", "NICU", "Emergency", "Labour room", "Blood bank", "Dialysis", "Laboratory"]).req().col(), text("check", "Check").col(),
          pick("result", "Result", PASS_FAIL).col(), date("next", "Next check").col(), long("remarks", "Remarks")],
        CHECK, CHECK_CLOSED).due(&["next"]),
    reg("earthing", "Mnt4d", "Earthing tests", "Earth pit resistance tests and when the next is due.",
        &[date("date", "Date").req().col(), text("pit", "Earth pit / location").req().col(), num("ohm", "Resistance (Ω)").col(), text("by", "Tested by"), date("next", "Next test").col(), long("remarks", "Remarks")],
        CHECK, CHECK_CLOSED).due(&["next"]),
    // ---------------- Administration ----------------
    reg("licence", "Adm3a", "Licences", "The hospital's registrations and licences, and when each must be renewed.",
        &[text("name", "Licence").req().col(), text("number", "Number").col(), text("authority", "Issued by").col(), date("issued", "Issued on"), date("validTill", "Valid till").col(), long("remarks", "Remarks")],
        &["Valid", "Renewal applied", "Expired"], &[]).due(&["validTill"]),
    reg("mlc", "Adm1b", "Medico-legal", "Medico-legal cases: what happened, and when and to whom the police were informed.",
        &[pick("nature", "Nature", &["Road accident", "Assault", "Poisoning", "Burns", "Fall", "Sexual assault", "Brought dead", "Other"]).req().col(), text("broughtBy", "Brought by").col(), text("station", "Police station").col(),
          text("informedAt", "Police informed at"), text("officer", "Officer / buckle no."), long("injuries", "Injuries noted"), long("remarks", "Remarks")],
        &["Open", "Police informed", "Closed"], &["Closed"]).patient(Link::Required).numbered("MLC").prints(sheet("Medico-legal record")).also(CHART),
    reg("death", "Adm1b", "Deaths", "Deaths in the hospital: time, cause, who declared it and to whom the body was handed.",
        &[date("date", "Date of death").req().col(), text("time", "Time").col(), text("cause", "Immediate cause").req().col(), text("antecedent", "Antecedent cause"), text("underlying", "Underlying cause"),
          pick("manner", "Manner", &["Natural", "Accident", "Suicide", "Homicide", "Not known"]), text("declaredBy", "Declared by").col(), tick("mlc", "Medico-legal"), text("handedTo", "Body handed to"), text("relation", "Relation")],
        RECORDED, RECORDED).patient(Link::Required).prints(sheet("Death summary")).also(CHART),
    reg("record-request", "Adm1b", "Record requests", "Requests for copies of a patient's records, and when they were given.",
        &[text("requestedBy", "Requested by").req().col(), text("relation", "Relation").col(), text("purpose", "Purpose").col(), long("documents", "Documents asked"), tick("idSeen", "Identity checked"), date("givenOn", "Given on").col()],
        &["Requested", "Approved", "Given", "Refused"], &["Given", "Refused"]).patient(Link::Required).numbered("REC"),
    reg("certificate", "Adm1b", "Certificates", "Medical, fitness, sick-leave and attendance certificates and referral letters, printed on the letterhead.",
        &[pick("kind", "Kind", &["Medical certificate", "Fitness certificate", "Sick leave", "Attendance", "Referral letter"]).req().col(), text("diagnosis", "Diagnosis").col(), date("from", "From").col(), date("to", "To").col(), long("advice", "Advice / remarks")],
        &["Issued", "Cancelled"], &["Cancelled"]).patient(Link::Required).numbered("CERT").also(CHART)
        .prints(Print { title: "Certificate", by: Some("kind"), texts: CERT_TEXTS, sign: &["Doctor's signature and registration no."] }),
    reg("consent", "Adm1b", "Consents", "Consent forms printed with the patient's details, to be signed on paper.",
        &[pick("kind", "Kind", &["General consent", "Procedure or surgery", "Anaesthesia", "Blood transfusion", "High risk", "Leaving against advice", "HIV test"]).req().col(), text("procedure", "Procedure").col(), text("doctor", "Doctor").col(),
          text("signer", "Signed by").col(), text("relation", "Relation (or Self)"), text("language", "Explained in"), tick("signed", "Signed copy filed")],
        &["Printed", "Signed", "Withdrawn"], &["Withdrawn"]).patient(Link::Required).numbered("CON").also(CHART)
        .prints(Print { title: "Consent", by: Some("kind"), texts: CONSENT_TEXTS, sign: &["Patient / relative: name, signature, date, time", "Witness: name, signature", "Doctor: name, signature, date, time"] }),
    reg("incident", "Adm1d", "Incidents", "Anything that harmed or could have harmed a patient, a visitor or staff. Any member of staff can report one.",
        &[pick("kind", "Kind", &["Needle-stick", "Fall", "Medication error", "Violence", "Fire", "Equipment", "Near miss", "Other"]).req().col(), date("date", "Date").req().col(), text("place", "Place").col(), text("people", "People involved"),
          long("what", "What happened").req(), long("action", "Immediate action"), long("cause", "Root cause"), long("prevention", "Prevention")],
        &["Reported", "Investigating", "Closed"], &["Closed"]).patient(Link::Optional).numbered("INC").prints(sheet("Incident report")).also(ANY_STAFF),
    reg("fire-check", "Adm1d", "Fire safety", "Extinguishers, hydrants, alarms, exits, mock drills and the fire certificate.",
        &[date("date", "Date").req().col(), pick("item", "Item", &["Extinguisher", "Hydrant", "Alarm", "Exit route", "Mock drill", "Fire certificate"]).req().col(), text("location", "Location").col(), pick("result", "Result", PASS_FAIL).col(),
          date("next", "Next due").col(), long("remarks", "Remarks")],
        CHECK, CHECK_CLOSED).due(&["next"]),
    reg("claim", "Adm2c", "Claims", "Insurance and scheme claims from pre-authorisation to settlement.",
        &[text("insurer", "Insurer / TPA").req().col(), pick("kind", "Kind", &["Cashless", "Reimbursement", "Government scheme"]).col(), text("policy", "Policy / card no."), text("preauthNo", "Pre-auth no."), num("preauth", "Pre-auth (₹)"),
          num("claimed", "Claimed (₹)").col(), num("approved", "Approved (₹)").col(), num("settled", "Settled (₹)").col(), date("settledOn", "Settled on"), long("remarks", "Query / remarks")],
        &["Pre-auth sent", "Approved", "Query", "Claim sent", "Settled", "Rejected"], &["Settled", "Rejected"]).patient(Link::Required).numbered("CLM"),
    reg("expense", "Adm2d", "Expenses", "Money the hospital pays out, by head.",
        &[date("date", "Date").req().col(), text("paidTo", "Paid to").req().col(), pick("head", "Head", &["Salary", "Rent", "Electricity", "Medicines", "Consumables", "Repairs", "Housekeeping", "Food", "Transport", "Fees", "Tax", "Other"]).req().col(),
          num("amount", "Amount (₹)").req().col(), pick("mode", "Mode", &["Cash", "Bank", "UPI", "Cheque"]).col(), text("billNo", "Bill no."), long("remarks", "Remarks")],
        &["Paid", "Unpaid"], &["Paid"]).numbered("EXP").prints(sheet("Payment voucher")),
    reg("day-close", "Adm2d", "Day closing", "The cash counted at the end of each day against what the bills say.",
        &[date("date", "Date").req().col(), num("counted", "Cash counted (₹)").req().col(), num("system", "Cash as per bills (₹)").col(), num("banked", "Put in bank (₹)").col(), text("by", "Counted by").col(), long("remarks", "Difference / remarks")],
        RECORDED, RECORDED),
    reg("vendor", "Adm4b", "Vendors", "Suppliers, their licences and terms.",
        &[text("name", "Vendor").req().col(), text("contact", "Contact person").col(), text("phone", "Phone").col(), text("gstin", "GSTIN"), text("licence", "Drug licence"), text("supplies", "Supplies").col(), text("terms", "Payment terms"), long("notes", "Notes")],
        &["Active", "Stopped"], &["Stopped"]),
    reg("purchase-order", "Adm4b", "Orders", "Purchase orders sent to vendors, printed on the letterhead.",
        &[text("vendor", "Vendor").req().col(), date("date", "Date").req().col(), long("items", "Items and quantities").req(), num("amount", "Amount (₹)").col(), date("expected", "Expected on").col(), date("receivedOn", "Received on"), text("invoice", "Invoice no.")],
        &["Draft", "Ordered", "Part received", "Received", "Cancelled"], &["Received", "Cancelled"]).due(&["expected"]).numbered("PO").prints(sheet("Purchase order")),
    // ---------------- Medical sections without their own screens ----------------
    reg("staff-health", "Med2b", "Staff health", "Staff health checks and vaccines, and when the next is due.",
        &[text("staff", "Staff member").req().col(), pick("kind", "Kind", &["Pre-employment check", "Annual check", "Hepatitis B vaccine", "Needle-stick follow-up", "TB screen", "Other"]).req().col(), date("date", "Date").req().col(),
          text("result", "Result").col(), date("next", "Next due").col(), long("remarks", "Remarks")],
        &["Due", "Done"], DONE).due(&["next"]),
    reg("infection", "Med2c", "Infections", "Hospital-acquired infections, resistant organisms and notifiable diseases.",
        &[pick("kind", "Kind", &["Catheter urine infection", "Central line infection", "Ventilator pneumonia", "Surgical site infection", "Resistant organism", "Notifiable disease", "Outbreak", "Other"]).req().col(), date("date", "Date").req().col(),
          text("ward", "Ward").col(), text("organism", "Organism").col(), pick("isolation", "Isolation", &["None", "Contact", "Droplet", "Airborne"]), long("action", "Action taken")],
        &["Open", "Closed"], &["Closed"]).patient(Link::Optional).also(CHART),
    reg("hand-hygiene", "Med2c", "Hygiene audit", "Hand-hygiene audits: chances seen and chances taken.",
        &[date("date", "Date").req().col(), text("area", "Area").req().col(), num("chances", "Chances seen").req().col(), num("done", "Done").req().col(), text("auditor", "Auditor"), long("remarks", "Remarks")],
        RECORDED, RECORDED),
    reg("tele-consult", "Med2d", "Teleconsults", "Consultations by phone or video: identity checked, consent taken, advice given.",
        &[date("date", "Date").req().col(), pick("mode", "Mode", &["Video", "Audio", "Text"]).req().col(), tick("identity", "Identity checked"), tick("consent", "Consent taken"), text("complaint", "Complaint").col(), long("advice", "Advice"),
          tick("prescription", "Prescription given"), date("followUp", "Follow-up").col()],
        &["Booked", "Done", "Missed"], &["Done", "Missed"]).due(&["followUp"]).patient(Link::Required).also(CHART),
    reg("delivery", "Med3c", "Deliveries", "The labour room register.",
        &[date("date", "Date").req().col(), text("time", "Time").col(), pick("mode", "Mode", &["Normal", "Assisted", "Caesarean"]).req().col(), text("obstetric", "Gravida / para"), num("weeks", "Weeks"), pick("outcome", "Outcome", &["Live birth", "Stillbirth"]).col(),
          pick("babySex", "Baby", &["Girl", "Boy", "Other"]), num("weight", "Birth weight (g)").col(), text("apgar", "Apgar 1 / 5 min"), long("complications", "Complications"), text("by", "Conducted by")],
        RECORDED, RECORDED).patient(Link::Required).numbered("DLV").also(CHART),
    reg("antenatal", "Med3c", "Antenatal", "Pregnant women under care: expected date, risk and next visit.",
        &[date("lmp", "Last period").col(), date("edd", "Expected date").req().col(), text("obstetric", "Gravida / para").col(), pick("group", "Blood group", GROUPS), pick("risk", "Risk", &["Low", "High"]).col(), long("riskNotes", "Risk notes"), date("next", "Next visit").col()],
        &["Following", "Delivered", "Referred"], &["Delivered", "Referred"]).due(&["next"]).patient(Link::Required).also(CHART),
    reg("daycare", "Med3d", "Day care", "Day-care procedures: in, out and how the patient left.",
        &[date("date", "Date").req().col(), text("procedure", "Procedure").req().col(), text("doctor", "Doctor").col(), pick("anaesthesia", "Anaesthesia", &["None", "Local", "Sedation", "Regional", "General"]), text("inTime", "In"), text("outTime", "Out"),
          text("condition", "Condition on leaving"), long("remarks", "Remarks")],
        &["Booked", "In", "Sent home", "Admitted"], &["Sent home", "Admitted"]).patient(Link::Required).also(CHART),
    reg("blood-unit", "Med4c", "Blood stock", "Each unit of blood or component in the bank, and its expiry.",
        &[text("unit", "Unit no.").req().col(), pick("component", "Component", COMPONENTS).req().col(), pick("group", "Group", GROUPS).req().col(), date("collected", "Collected on"), date("expires", "Expires").req().col(), text("source", "Source"),
          tick("screened", "Screening tests negative")],
        &["In stock", "Reserved", "Issued", "Discarded"], &["Issued", "Discarded"]).due(&["expires"]),
    reg("blood-issue", "Med4c", "Blood issues", "Blood asked for a patient: cross-match, issue, transfusion and any reaction.",
        &[pick("component", "Component", COMPONENTS).req().col(), pick("group", "Group", GROUPS).req().col(), num("units", "Units").req().col(), text("unitNos", "Unit nos."), pick("crossMatch", "Cross-match", &["Compatible", "Incompatible", "Emergency release"]).col(),
          text("ward", "Issued to").col(), text("started", "Started at"), tick("reaction", "Reaction"), long("reactionNotes", "Reaction notes")],
        &["Requested", "Cross-matched", "Issued", "Transfused", "Returned"], &["Transfused", "Returned"]).patient(Link::Required).numbered("BI").also(CHART),
    reg("donor", "Med4c", "Donors", "Blood donors and when they last gave.",
        &[text("name", "Donor").req().col(), num("age", "Age"), pick("sex", "Sex", &["Female", "Male", "Other"]), pick("group", "Group", GROUPS).col(), text("phone", "Phone").col(), date("last", "Last donated").col(), long("remarks", "Remarks")],
        &["Active", "Deferred"], &[]),
    reg("diet-order", "Med4d", "Diet orders", "The diet each admitted patient is to get; the kitchen works from this list.",
        &[pick("diet", "Diet", &["Normal", "Soft", "Liquid", "Diabetic", "Renal", "Low salt", "High protein", "Nil by mouth", "Tube feed"]).req().col(), date("from", "From").col(), text("avoid", "Allergies / avoid").col(), long("instructions", "Instructions")],
        &["Active", "Stopped"], &["Stopped"]).patient(Link::Required).also(CHART),
    reg("nutrition-screen", "Med4d", "Screening", "Nutrition screening: weight, appetite, risk and plan.",
        &[date("date", "Date").req().col(), num("weight", "Weight (kg)").col(), num("height", "Height (cm)"), pick("loss", "Weight loss", &["None", "1–5 kg", "More than 5 kg"]), pick("appetite", "Appetite", &["Good", "Poor", "Very poor"]),
          pick("risk", "Risk", &["Low", "Medium", "High"]).req().col(), long("plan", "Plan")],
        &["Open", "Reviewed"], &["Reviewed"]).patient(Link::Required).also(CHART),
    // ---------------- Education: Training ----------------
    reg("cme", "Edu1a", "CME sessions", "Continuing medical education: sessions, speakers, credit hours and who came.",
        &[text("title", "Topic").req().col(), date("date", "Date").req().col(), text("speaker", "Speaker").col(), num("hours", "Credit hours").col(), text("venue", "Venue"), long("attendees", "Attendees")],
        PLAN, PLAN_CLOSED),
    reg("competency", "Edu1b", "Competency", "Skills each member of staff has been assessed in, and until when.",
        &[text("staff", "Staff member").req().col(), text("skill", "Skill").req().col(), date("assessed", "Assessed on").col(), text("assessor", "Assessor"), pick("result", "Result", &["Competent", "Needs practice"]).col(), date("validTill", "Valid till").col()],
        &["Current", "Lapsed"], &[]).due(&["validTill"]),
    reg("resident", "Edu1c", "Residents", "Residents, interns and students posted here.",
        &[text("name", "Name").req().col(), text("course", "Course").col(), text("year", "Year").col(), text("guide", "Guide").col(), date("joined", "Joined"), date("ends", "Ends").col(), tick("logbook", "Logbook up to date"), long("remarks", "Remarks")],
        &["Active", "Completed", "Left"], &["Completed", "Left"]).due(&["ends"]),
    reg("teaching", "Edu1d", "Teaching", "Classes, bedside teaching, case discussions and journal clubs.",
        &[text("topic", "Topic").req().col(), date("date", "Date").req().col(), text("teacher", "Teacher").col(), pick("kind", "Kind", &["Lecture", "Bedside", "Case discussion", "Journal club", "Skill station"]).col(), text("audience", "For"), num("attended", "Attended"), long("notes", "Notes")],
        PLAN, PLAN_CLOSED),
    // ---------------- Education: Simulation ----------------
    reg("scenario", "Edu2a", "Scenarios", "Practice scenarios: what they teach, what is needed and the script.",
        &[text("title", "Scenario").req().col(), pick("kind", "Kind", &["Cardiac arrest", "Trauma", "Obstetric", "Newborn", "Fire", "Disaster", "Other"]).col(), long("objectives", "Objectives"), long("needs", "Equipment needed"), long("script", "Script")],
        &["Draft", "Ready", "Retired"], &["Retired"]).prints(sheet("Practice scenario")),
    reg("sim-safety", "Edu2b", "Safety checks", "Before a practice session: nothing from the practice can reach a real patient.",
        &[date("date", "Date").req().col(), text("session", "Session").req().col(), tick("medicines", "Real medicines removed"), tick("labelled", "Practice equipment labelled"), tick("marked", "Area marked"), tick("briefed", "Everyone briefed"), text("by", "Checked by").col()],
        CHECK, CHECK_CLOSED),
    reg("drill", "Edu2c", "Drills", "Fire, code blue, disaster and evacuation drills: how it went and what to fix.",
        &[date("date", "Date").req().col(), pick("kind", "Kind", &["Fire", "Code blue", "Disaster", "Evacuation", "Missing child", "Other"]).req().col(), text("area", "Area").col(), num("people", "People"), num("response", "Response (min)").col(),
          long("gaps", "Gaps found"), long("actions", "Actions"), date("next", "Next drill").col()],
        PLAN, PLAN_CLOSED).due(&["next"]),
    reg("debrief", "Edu2d", "Debriefs", "What went well, what to improve and who will do it.",
        &[date("date", "Date").req().col(), text("session", "Session / drill").req().col(), text("ledBy", "Led by"), long("well", "Went well"), long("improve", "To improve"), text("owner", "Action owner").col(), date("by", "Action by").col()],
        OPEN_DONE, DONE).due(&["by"]),
    // ---------------- Education: Research ----------------
    reg("ethics", "Edu3a", "Ethics reviews", "Studies put to the ethics committee and its decisions.",
        &[text("title", "Study").req().col(), text("investigator", "Investigator").req().col(), pick("kind", "Kind", &["Clinical trial", "Observational", "Case report", "Audit", "Student thesis"]).col(), date("submitted", "Submitted"), date("meeting", "Meeting"),
          pick("decision", "Decision", &["Approved", "Modify", "Rejected", "Exempt"]).col(), date("validTill", "Valid till").col(), long("conditions", "Conditions")],
        &["Submitted", "Under review", "Decided", "Closed"], &["Closed"]).due(&["validTill"]).numbered("EC"),
    reg("dataset", "Edu3b", "Datasets", "Research data: who holds it, whether it names people, and when it must be destroyed.",
        &[text("name", "Dataset").req().col(), text("study", "Study").col(), text("custodian", "Custodian").col(), long("what", "What data"), tick("identifiable", "Names people"), tick("approved", "Ethics approved"), text("sharedWith", "Shared with"), date("destroyBy", "Destroy by").col()],
        &["Active", "Archived", "Destroyed"], &["Destroyed"]).due(&["destroyBy"]),
    reg("study-check", "Edu3c", "Study checks", "Oversight of running studies: consent audits, adverse events, deviations and progress reports.",
        &[text("study", "Study").req().col(), date("date", "Date").req().col(), pick("kind", "Kind", &["Consent audit", "Adverse event", "Protocol deviation", "Progress report", "Site visit"]).req().col(), long("finding", "Finding"), long("action", "Action"), date("next", "Next due").col()],
        &["Open", "Closed"], &["Closed"]).due(&["next"]),
    // ---------------- Education: Patient education ----------------
    reg("leaflet", "Edu4a", "Leaflets", "Leaflets for patients, printed on the letterhead.",
        &[text("title", "Title").req().col(), text("topic", "Topic").col(), text("language", "Language").col(), long("text", "Text").req(), date("reviewed", "Reviewed on"), date("reviewBy", "Review by").col()],
        &["Draft", "Approved", "Retired"], &["Retired"]).due(&["reviewBy"])
        .prints(Print { title: "Patient information", by: None, texts: &[("", "{text}")], sign: &[] }),
    reg("education-plan", "Edu4b", "Education plans", "What each patient or family is to be taught, by whom and by when.",
        &[text("topic", "Topic").req().col(), text("leaflet", "Leaflet").col(), text("assignedTo", "Assigned to").col(), date("by", "By").col(), long("remarks", "Remarks")],
        &["Assigned", "Done"], DONE).due(&["by"]).patient(Link::Required).also(CHART),
    reg("education-session", "Edu4c", "Sessions", "Teaching given to patients and families.",
        &[date("date", "Date").req().col(), text("topic", "Topic").req().col(), pick("method", "Method", &["Talk", "Demonstration", "Video", "Leaflet", "Group class"]).col(), text("by", "Given by").col(), pick("to", "Given to", &["Patient", "Relative", "Both"]), num("minutes", "Minutes")],
        DONE, DONE).patient(Link::Optional).also(CHART),
    reg("teach-back", "Edu4d", "Teach-back", "Could the patient explain it back? If not, when it will be repeated.",
        &[date("date", "Date").req().col(), text("topic", "Topic").req().col(), pick("understood", "Could explain", &["Fully", "Partly", "No"]).req().col(), tick("repeat", "Needs repeating"), date("repeatOn", "Repeat on").col(), long("remarks", "Remarks")],
        OPEN_DONE, DONE).due(&["repeatOn"]).patient(Link::Required).also(CHART),
];

pub fn find(code: &str) -> Option<&'static Register> {
    REGISTERS.iter().find(|r| r.code == code)
}

/// The sections that keep at least one register.
pub fn sections() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    for r in REGISTERS {
        if !out.contains(&r.section) {
            out.push(r.section);
        }
    }
    out
}

fn date_ok(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok_and(|d| (1900..=2200).contains(&chrono::Datelike::year(&d)))
}

impl Register {
    /// The description the screens are drawn from.
    pub fn describe(&self) -> Value {
        json!({
            "code": self.code, "section": self.section, "name": self.name, "help": self.help,
            "fields": self.fields.iter().map(|f| {
                let (kind, options): (&str, &[&str]) = match f.kind {
                    Kind::Text => ("text", &[]), Kind::Long => ("long", &[]), Kind::Number => ("number", &[]), Kind::Date => ("date", &[]), Kind::Check => ("check", &[]),
                    Kind::Choice(o) => ("choice", o),
                };
                json!({ "key": f.key, "label": f.label, "kind": kind, "options": options, "required": f.required, "list": f.list })
            }).collect::<Vec<_>>(),
            "statuses": self.statuses, "closed": self.closed, "due": self.due,
            "patient": match self.patient { Link::No => "no", Link::Optional => "optional", Link::Required => "required" },
            "numbered": self.prefix.is_some(),
            "prints": self.print.is_some(),
        })
    }

    pub fn is_closed(&self, status: &str) -> bool {
        self.closed.contains(&status)
    }

    /// Checks what was typed against the description and returns it tidied (empty answers dropped), or what is wrong.
    pub fn clean(&self, data: &Value) -> Result<Map<String, Value>, Vec<String>> {
        let empty = Map::new();
        let given = data.as_object().unwrap_or(&empty);
        let mut errs: Vec<String> = given.keys().filter(|k| !self.fields.iter().any(|f| f.key == k.as_str())).map(|k| format!("{k}: not a field of this register")).collect();
        let mut out = Map::new();
        for f in self.fields {
            let v = given.get(f.key).unwrap_or(&Value::Null);
            let kept: Option<Value> = match f.kind {
                Kind::Text | Kind::Long => match v {
                    Value::Null => None,
                    Value::String(s) => {
                        let (t, max) = (s.trim(), if f.kind == Kind::Long { 4000 } else { 200 });
                        if t.chars().count() > max {
                            errs.push(format!("{}: at most {max} characters", f.label));
                        }
                        (!t.is_empty()).then(|| json!(t))
                    }
                    _ => {
                        errs.push(format!("{}: must be text", f.label));
                        None
                    }
                },
                Kind::Number => match v {
                    Value::Null => None,
                    Value::Number(n) if n.as_f64().is_some_and(|x| x.is_finite() && (0.0..=1e9).contains(&x)) => Some(v.clone()),
                    _ => {
                        errs.push(format!("{}: must be a number from 0 upwards", f.label));
                        None
                    }
                },
                Kind::Date => match v {
                    Value::Null => None,
                    Value::String(s) if s.is_empty() => None,
                    Value::String(s) if date_ok(s) => Some(v.clone()),
                    _ => {
                        errs.push(format!("{}: must be a date", f.label));
                        None
                    }
                },
                Kind::Choice(options) => match v {
                    Value::Null => None,
                    Value::String(s) if s.is_empty() => None,
                    Value::String(s) if options.contains(&s.as_str()) => Some(v.clone()),
                    _ => {
                        errs.push(format!("{}: choose one of the listed answers", f.label));
                        None
                    }
                },
                Kind::Check => match v {
                    Value::Null | Value::Bool(false) => None,
                    Value::Bool(true) => Some(json!(true)),
                    _ => {
                        errs.push(format!("{}: must be yes or no", f.label));
                        None
                    }
                },
            };
            match kept {
                Some(k) => {
                    out.insert(f.key.to_string(), k);
                }
                None if f.required => errs.push(format!("{}: needed", f.label)),
                None => {}
            }
        }
        if errs.is_empty() { Ok(out) } else { Err(errs) }
    }

    /// What names the entry in a list: its first field.
    pub fn title(&self, data: &Map<String, Value>) -> String {
        self.fields.first().and_then(|f| data.get(f.key)).map(show).unwrap_or_default()
    }

    /// The day the entry is next due: the earliest of its due dates.
    pub fn due_on(&self, data: &Map<String, Value>) -> Option<String> {
        self.due.iter().filter_map(|k| data.get(*k).and_then(|v| v.as_str())).filter(|s| date_ok(s)).min().map(String::from)
    }
}

/// A stored answer as text.
pub fn show(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "Yes".into(),
        Value::Bool(false) | Value::Null => String::new(),
        Value::Number(n) => match n.as_f64() {
            Some(x) if x.fract() == 0.0 && x.abs() < 1e15 => format!("{}", x as i64),
            Some(x) => format!("{x}"),
            None => n.to_string(),
        },
        other => other.to_string(),
    }
}

/// Fills a wording: `{key}` becomes what `get` gives for it. An answer that is missing leaves a line to write on.
pub fn fill(wording: &str, get: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = wording;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j) if after[..j].chars().all(|c| c.is_ascii_alphanumeric()) && j > 0 => {
                match get(&after[..j]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                    Some(v) => out.push_str(&v),
                    None => out.push_str("______________"),
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::subdivisions;

    #[test]
    fn every_register_is_well_formed() {
        let sections: Vec<String> = subdivisions().map(|s| s.sub.code.clone()).collect();
        let mut codes = std::collections::HashSet::new();
        let mut prefixes = std::collections::HashSet::new();
        for r in REGISTERS {
            assert!(codes.insert(r.code), "{} is defined twice", r.code);
            assert!(sections.contains(&r.section.to_string()), "{}: unknown section {}", r.code, r.section);
            assert!(r.code.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'), "{}", r.code);
            assert!(!r.fields.is_empty() && !r.statuses.is_empty(), "{}", r.code);
            assert!(r.name.split_whitespace().count() <= 2, "{}: the name '{}' should be one or two words", r.code, r.name);
            let mut keys = std::collections::HashSet::new();
            for f in r.fields {
                assert!(keys.insert(f.key), "{}: field {} twice", r.code, f.key);
                assert!(f.key.chars().all(|c| c.is_ascii_alphanumeric()), "{}: field key {}", r.code, f.key);
                if let Kind::Choice(o) = f.kind {
                    assert!(o.len() >= 2, "{}.{}", r.code, f.key);
                }
            }
            assert!(r.fields.iter().filter(|f| f.list).count() >= 2, "{}: at least two list columns", r.code);
            for c in r.closed {
                assert!(r.statuses.contains(c), "{}: closed status {c} is not a status", r.code);
            }
            for d in r.due {
                assert!(r.fields.iter().any(|f| f.key == *d && f.kind == Kind::Date), "{}: due field {d} must be a date field", r.code);
            }
            if let Some(p) = r.prefix {
                assert!(prefixes.insert(p), "{}: prefix {p} used twice", r.code);
            }
            if let Some(p) = r.print {
                if let Some(by) = p.by {
                    let Some(Kind::Choice(options)) = r.fields.iter().find(|f| f.key == by).map(|f| f.kind) else { panic!("{}: print.by must be a choice field", r.code) };
                    for o in options {
                        assert!(p.texts.iter().any(|(k, _)| k == o), "{}: no wording for {o}", r.code);
                    }
                }
                // Every {word} in a wording is a field of the register or one of the known words.
                for (_, text) in p.texts {
                    let mut rest = *text;
                    while let Some(i) = rest.find('{') {
                        let j = rest[i..].find('}').expect("closing brace") + i;
                        let key = &rest[i + 1..j];
                        assert!(["patient", "age", "sex", "uhid", "address", "today", "number", "hospital"].contains(&key) || r.fields.iter().any(|f| f.key == key), "{}: unknown word {{{key}}}", r.code);
                        rest = &rest[j + 1..];
                    }
                }
            }
        }
        // Every maintenance and education section has at least one register (Edu3d keeps the clinical protocols instead).
        for s in sections.iter().filter(|s| (s.starts_with("Mnt") || s.starts_with("Edu")) && s.as_str() != "Edu3d") {
            assert!(REGISTERS.iter().any(|r| r.section == s), "{s} has no register");
        }
    }

    #[test]
    fn answers_are_checked_and_tidied() {
        let r = find("equipment").unwrap();
        let ok = r.clean(&json!({ "name": "  Defibrillator ", "serial": "", "nextService": "2027-03-01", "amcTill": "2027-01-15", "notes": null })).unwrap();
        assert_eq!(ok.get("name"), Some(&json!("Defibrillator")));
        assert!(!ok.contains_key("serial") && !ok.contains_key("notes"));
        assert_eq!(r.title(&ok), "Defibrillator");
        assert_eq!(r.due_on(&ok).as_deref(), Some("2027-01-15"), "the earliest due date counts");
        let errs = r.clean(&json!({ "serial": "X1", "nextService": "soon", "colour": "red" })).unwrap_err();
        assert!(errs.iter().any(|e| e.starts_with("Equipment: needed")), "{errs:?}");
        assert!(errs.iter().any(|e| e.contains("must be a date")) && errs.iter().any(|e| e.contains("not a field")), "{errs:?}");
        let w = find("waste-log").unwrap();
        assert!(w.clean(&json!({ "date": "2026-12-24", "yellow": 4.5, "red": 2 })).is_ok());
        assert!(w.clean(&json!({ "date": "2026-12-24", "yellow": -1 })).is_err());
        assert!(w.clean(&json!({ "date": "2026-12-24", "yellow": "4" })).is_err());
        let c = find("consent").unwrap();
        assert!(c.clean(&json!({ "kind": "Tattoo" })).is_err());
        let done = c.clean(&json!({ "kind": "Anaesthesia", "signed": true, "doctor": "Mehta" })).unwrap();
        assert_eq!(done.get("signed"), Some(&json!(true)));
        assert!(c.clean(&json!({ "kind": "Anaesthesia", "signed": false })).unwrap().get("signed").is_none());
        assert!(c.is_closed("Withdrawn") && !c.is_closed("Signed"));
    }

    #[test]
    fn wordings_are_filled_and_gaps_left_to_write_on() {
        let get = |k: &str| match k {
            "patient" => Some("Ramesh Shah".to_string()),
            "from" => Some("24 Dec 2026".to_string()),
            "to" => Some(" ".to_string()),
            _ => None,
        };
        assert_eq!(fill("{patient} needs rest from {from} to {to}. {advice}", get), "Ramesh Shah needs rest from 24 Dec 2026 to ______________. ______________");
        assert_eq!(fill("No words here { not one } {}", get), "No words here { not one } {}");
        assert_eq!(show(&json!(4.0)), "4");
        assert_eq!(show(&json!(4.5)), "4.5");
        assert_eq!(show(&json!(true)), "Yes");
    }
}
