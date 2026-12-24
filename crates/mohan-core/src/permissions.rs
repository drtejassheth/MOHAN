//! Permission codes are prefixed with their owning ring subdivision.
//! The server is the only enforcement point; the client uses this list for display only.

pub const PERMISSIONS: &[(&str, &str)] = &[
    // Adm1a — patients (registration desk)
    ("Adm1a:patient.read", "Find patients and view their details and visits"),
    ("Adm1a:patient.edit", "Edit patient details and confirm identity"),
    ("Adm1a:appointment.manage", "Book, reschedule, cancel and check in appointments"),
    ("Adm1a:message.send", "Send appointment and follow-up reminders to patients"),
    // Adm1c — rosters and staff credentials
    ("Adm1c:staff.manage", "Keep staff credentials and the duty roster"),
    ("Adm1c:hr.manage", "Keep staff records, leave, attendance, claims, hiring, appraisals and training"),
    ("Adm2d:payroll.manage", "Set salaries, run payroll, pay claims and advances, settle final dues"),
    // Adm2 — finance
    ("Adm2a:bill.manage", "Add charges, discounts and set prices on patient bills"),
    ("Adm2b:payment.take", "Take payments and print receipts"),
    // Adm3a/b — users, integrations, reports
    ("Adm3a:user.manage", "Add users and change their roles"),
    ("Adm3a:hospital.manage", "Keep the hospital's name, address, registration numbers and letterhead"),
    ("Adm3b:fhir.export", "Export a patient's record as a FHIR bundle; send monthly figures"),
    ("Adm3d:report.view", "View hospital reports and find groups of patients"),
    // Adm4 — stores and pharmacy
    ("Adm4c:stock.manage", "Receive stock, count stock, issue stock to sections"),
    ("Adm4d:dispense", "Dispense prescriptions from the pharmacy"),
    // Med3a — wards
    ("Med3a:bed.configure", "Set up bed types and beds in wards"),
    // Adm3a — identity & access
    ("Adm3a:breakglass.request", "Request time-limited emergency clinical access"),
    ("Adm3a:breakglass.review", "Review break-glass events after the fact"),
    // Adm3c — platform tasks, health
    ("Adm3c:task.create", "Create cross-ring tasks"),
    ("Adm3c:task.read_all", "Read tasks for every subdivision"),
    ("Adm3c:outbox.read", "View integration/outbox queue status"),
    // Adm3d — audit
    ("Adm3d:audit.read", "Read the audit log"),
    // Adm4a — item & vendor masters
    ("Adm4a:item.read", "Read item master"),
    ("Adm4a:item.create", "Create item master records"),
    // Med2a — clinical chart (Phase 2 placeholder; used to exercise break-glass policy)
    ("Med2a:chart.read", "Read clinical chart of assigned patients"),
    ("Med2a:chart.write", "Record vitals, allergies, problems, notes, forms and files in the chart"),
    ("Med2a:order.place", "Order lab tests, imaging and medicines"),
    ("Med2a:rx.write", "Write, issue and cancel prescriptions"),
    ("Med3b:theatre.schedule", "Schedule operations and run the theatre list"),
    ("Med4a:lab.work", "Collect samples and enter lab results"),
    ("Med4b:imaging.work", "Perform imaging and enter reports"),
    ("Med2a:radha.import", "Import a patient's records shared from the RADHA app (.radha file + share code)"),
    ("Med2a:radha.read", "View imported RADHA patient records"),
    ("Med2a:radha.edit", "Correct imported RADHA records and send an updated file back to the patient"),
    // Med1a — ED registration, triage, flow
    ("Med1a:board.view", "View the ED board and ED episodes"),
    ("Med1a:episode.register", "Register ED arrivals (incl. unknown patients)"),
    ("Med1a:triage.record", "Record triage assessments"),
    ("Med1a:episode.update", "Move ED patients between areas/status, assign doctor, record checklists"),
    ("Med1a:disposition.record", "Record ED disposition"),
    // Med1b — trauma
    ("Med1b:trauma.record", "Record trauma assessments"),
    ("Med1b:mtp.activate", "Activate / deactivate the massive transfusion protocol"),
    // Med1c — burns
    ("Med1c:burn.assess", "Record burn assessments and fluid estimates"),
    ("Med1c:fluid.authorize", "Authorize a burn fluid plan as an order"),
    ("Med1c:fluid.record", "Record fluid administration"),
    // Med1d — code runner
    ("Med1d:code.run", "Start and document resuscitation (code) events"),
    // Edu3d — clinical content governance
    ("Edu3d:content.read", "Read the clinical protocol registry"),
    ("Edu3d:content.approve", "Approve or retire clinical protocol versions"),
    ("Edu3d:form.design", "Design and publish clinical forms"),
];

/// Permissions a break-glass grant may temporarily confer (clinical read only).
pub const BREAK_GLASS_ELIGIBLE: &[&str] = &["Med2a:chart.read"];

/// Queue permissions are derived per subdivision: `<code>:queue.view` and `<code>:queue.work`.
/// They are stored as ordinary permission rows so roles can be granted queue access per subdivision.
pub fn queue_permission(subdivision_code: &str, kind: QueueAccess) -> String {
    format!("{subdivision_code}:queue.{}", kind.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueAccess {
    View,
    Work,
}

impl QueueAccess {
    pub fn as_str(self) -> &'static str {
        match self {
            QueueAccess::View => "view",
            QueueAccess::Work => "work",
        }
    }
}

pub fn is_known_permission(code: &str) -> bool {
    PERMISSIONS.iter().any(|(c, _)| *c == code)
}
