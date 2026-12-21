//! Helpers shared by the HR and payroll modules (features modelled on Frappe HRMS; MOHAN's own code).
//!
//! Who may do what:
//!  - every signed-in staff member works with their own record (leave, attendance, claims, goals, payslips);
//!  - a supervisor (staff_profile.supervisor_id) and the HR office decide requests — nobody decides their own;
//!  - `Adm1c:hr.manage` keeps the HR office's records; `Adm2d:payroll.manage` keeps pay.
use crate::db::{P, RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::tasks::{NewTask, insert_task};
use crate::p;
use crate::platform::context::Ctx;
use chrono::{Datelike, NaiveDate};
use mohan_core::hr::ShiftWindow;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const HR: &str = "Adm1c:hr.manage";
pub const PAY: &str = "Adm2d:payroll.manage";
/// The section HR work belongs to (origin of the tasks it sends).
pub const HR_UNIT: &str = "Adm1c";

/// Today in India (the hospital's day).
pub fn today() -> NaiveDate {
    (chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive()
}

pub fn is_master(ctx: &Ctx) -> bool {
    ctx.roles.iter().any(|r| r == "dev_master")
}

/// A required date; a wrong one is reported and today is returned so checking can go on.
pub fn date_req(errs: &mut Vec<String>, path: &str, s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").unwrap_or_else(|_| {
        errs.push(format!("{path}: use YYYY-MM-DD"));
        today()
    })
}

pub fn date_opt(errs: &mut Vec<String>, path: &str, s: &Option<String>) -> Option<NaiveDate> {
    let t = s.as_ref().map(|x| x.trim()).filter(|x| !x.is_empty())?;
    Some(date_req(errs, path, t))
}

/// An amount in paise between 1 and `max`.
pub fn money(errs: &mut Vec<String>, path: &str, x: i64, max: i64) -> i64 {
    if x < 1 || x > max {
        errs.push(format!("{path}: must be between 0.01 and {}", max / 100));
    }
    x
}

pub fn month_req(errs: &mut Vec<String>, path: &str, s: &str) -> (NaiveDate, u32) {
    mohan_core::hr::month_bounds(s.trim()).unwrap_or_else(|| {
        errs.push(format!("{path}: use YYYY-MM"));
        (today(), 1)
    })
}

/// The staff member's name, or 404 when the id is not a user of this organization.
pub async fn staff_name(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<String> {
    if !crate::modules::ed_common::is_uuid(id) {
        return Err(ApiError::not_found("Staff member"));
    }
    q.opt("SELECT display_name FROM app_user WHERE id = $1 AND org_id = $2", &p![id, &ctx.org_id])
        .await?
        .map(|r| r.s("display_name"))
        .ok_or_else(|| ApiError::not_found("Staff member"))
}

pub async fn supervises(q: &Tx<'_>, ctx: &Ctx, user_id: &str) -> ApiResult<bool> {
    Ok(q.opt("SELECT 1 AS x FROM staff_profile WHERE user_id = $1 AND supervisor_id = $2", &p![user_id, &ctx.user.id]).await?.is_some())
}

/// May decide a request made by `user_id`: the HR office or the person's supervisor, never the person themself.
pub async fn may_decide(q: &Tx<'_>, ctx: &Ctx, user_id: &str) -> ApiResult<()> {
    if is_master(ctx) {
        return Ok(());
    }
    if user_id == ctx.user.id {
        return Err(ApiError::forbidden("You cannot decide your own request"));
    }
    if ctx.has(HR) || supervises(q, ctx, user_id).await? {
        return Ok(());
    }
    Err(ApiError::forbidden("Only the HR office or the person's supervisor can decide this"))
}

/// May see `user_id`'s HR record: themself, their supervisor, the HR office, the accounts office.
pub async fn may_see(q: &Tx<'_>, ctx: &Ctx, user_id: &str) -> ApiResult<()> {
    if user_id == ctx.user.id || ctx.has(HR) || ctx.has(PAY) || supervises(q, ctx, user_id).await? {
        return Ok(());
    }
    Err(ApiError::forbidden("This staff record is not yours to see"))
}

/// SQL condition "this pending request is mine to decide" for a table aliased `a` that has facility_id and user_id.
/// Parameters $1..$4 are `decide_params`.
pub fn decidable(a: &str) -> String {
    format!(
        "{a}.facility_id = $1 AND ({a}.user_id <> $2 OR $4::boolean) AND ($3::boolean OR $4::boolean OR EXISTS \
         (SELECT 1 FROM staff_profile sp WHERE sp.user_id = {a}.user_id AND sp.supervisor_id = $2))"
    )
}

pub fn decide_params(ctx: &Ctx) -> Vec<P> {
    p![&ctx.facility_id, &ctx.user.id, ctx.has(HR), is_master(ctx)]
}

// ---------------- working days and the attendance sheet ----------------

/// Days in [from, to] that are not working days for this person. A rostered shift decides the day; without a
/// roster entry, hospital holidays and Sundays are off.
pub async fn days_off(q: &Tx<'_>, ctx: &Ctx, user_id: &str, from: NaiveDate, to: NaiveDate) -> ApiResult<HashSet<NaiveDate>> {
    let (f, t) = (from.to_string(), to.to_string());
    let roster: HashMap<String, String> = q
        .rows("SELECT day, shift FROM duty_shift WHERE facility_id = $1 AND user_id = $2 AND day BETWEEN $3::date AND $4::date", &p![&ctx.facility_id, user_id, &f, &t])
        .await?
        .into_iter()
        .map(|r| (r.s("day"), r.s("shift")))
        .collect();
    let holidays: HashSet<String> = q
        .rows("SELECT day FROM hr_holiday WHERE facility_id = $1 AND day BETWEEN $2::date AND $3::date", &p![&ctx.facility_id, &f, &t])
        .await?
        .into_iter()
        .map(|r| r.s("day"))
        .collect();
    let mut off = HashSet::new();
    let mut d = from;
    while d <= to {
        let key = d.to_string();
        let is_off = match roster.get(&key).map(String::as_str) {
            Some("off") => true,
            Some(_) => false,
            None => holidays.contains(&key) || d.weekday() == chrono::Weekday::Sun,
        };
        if is_off {
            off.insert(d);
        }
        let Some(n) = d.succ_opt() else { break };
        d = n;
    }
    Ok(off)
}

/// A shift's hours here: the hospital's own setting, else MOHAN's default.
pub async fn shift_window(q: &Tx<'_>, ctx: &Ctx, shift: &str) -> ApiResult<Option<ShiftWindow>> {
    let r = q
        .opt(
            "SELECT (extract(hour FROM starts) * 60 + extract(minute FROM starts))::int AS s,
                    (extract(hour FROM ends) * 60 + extract(minute FROM ends))::int AS e, grace_min AS g
               FROM hr_shift_time WHERE facility_id = $1 AND shift = $2",
            &p![&ctx.facility_id, shift],
        )
        .await?;
    Ok(match r {
        Some(r) => Some(ShiftWindow { start_min: r.i("s") as i32, end_min: r.i("e") as i32, grace_min: r.i("g") as i32 }),
        None => mohan_core::hr::default_shift(shift),
    })
}

/// One person's month, a code per day:
/// `P` present · `D` on duty elsewhere · `H` half day · `A` absent · `L` paid leave · `U` unpaid leave ·
/// `HL` half day + half paid leave · `HU` half day + half unpaid leave · `O` weekly off · `F` holiday ·
/// `N` a past working day with no mark · `` a working day still to come · `-` not employed that day.
pub struct Sheet {
    pub first: NaiveDate,
    pub days: u32,
    pub rows: HashMap<String, Vec<&'static str>>,
    pub overtime_min: HashMap<String, i64>,
    pub late: HashMap<String, i64>,
}

pub async fn sheet(q: &Tx<'_>, ctx: &Ctx, first: NaiveDate, days: u32, only: Option<&str>) -> ApiResult<Sheet> {
    let last = first + chrono::Duration::days(days as i64 - 1);
    let (f, t) = (first.to_string(), last.to_string());
    let who = only.map(String::from);
    let staff = q
        .rows(
            "SELECT user_id, joined_on, last_day FROM hr_employee WHERE facility_id = $1 AND ($2::uuid IS NULL OR user_id = $2::uuid)",
            &p![&ctx.facility_id, who.clone()],
        )
        .await?;
    let key = |r: &Value| (r.s("user_id"), r.s("day"));
    let roster: HashMap<(String, String), String> = q
        .rows(
            "SELECT user_id, day, shift FROM duty_shift WHERE facility_id = $1 AND day BETWEEN $2::date AND $3::date AND ($4::uuid IS NULL OR user_id = $4::uuid)",
            &p![&ctx.facility_id, &f, &t, who.clone()],
        )
        .await?
        .into_iter()
        .map(|r| (key(&r), r.s("shift")))
        .collect();
    let holidays: HashSet<String> = q
        .rows("SELECT day FROM hr_holiday WHERE facility_id = $1 AND day BETWEEN $2::date AND $3::date", &p![&ctx.facility_id, &f, &t])
        .await?
        .into_iter()
        .map(|r| r.s("day"))
        .collect();
    let marks: HashMap<(String, String), Value> = q
        .rows(
            "SELECT user_id, day, status, late_min, overtime_min FROM hr_attendance
              WHERE facility_id = $1 AND day BETWEEN $2::date AND $3::date AND ($4::uuid IS NULL OR user_id = $4::uuid)",
            &p![&ctx.facility_id, &f, &t, who.clone()],
        )
        .await?
        .into_iter()
        .map(|r| (key(&r), r))
        .collect();
    let leave = q
        .rows(
            "SELECT r.user_id, r.from_day, r.to_day, r.half_day, t.paid FROM hr_leave_request r JOIN hr_leave_type t ON t.code = r.leave_type
              WHERE r.facility_id = $1 AND r.status = 'approved' AND r.from_day <= $3::date AND r.to_day >= $2::date
                AND ($4::uuid IS NULL OR r.user_id = $4::uuid)",
            &p![&ctx.facility_id, &f, &t, who],
        )
        .await?;
    // Approved work travel counts as on duty without anyone marking it.
    let travel = q
        .rows(
            "SELECT user_id, from_day, to_day FROM hr_travel_request WHERE facility_id = $1 AND status = 'approved' AND from_day <= $3::date AND to_day >= $2::date",
            &p![&ctx.facility_id, &f, &t],
        )
        .await?;
    let now = today();
    let date = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    let mut out = Sheet { first, days, rows: HashMap::new(), overtime_min: HashMap::new(), late: HashMap::new() };
    for e in staff {
        let uid = e.s("user_id");
        let joined = date(&e.s("joined_on")).unwrap_or(first);
        let left = e.os("last_day").and_then(|d| date(&d));
        let mine: Vec<(NaiveDate, NaiveDate, bool, bool)> = leave
            .iter()
            .filter(|l| l.s("user_id") == uid)
            .filter_map(|l| Some((date(&l.s("from_day"))?, date(&l.s("to_day"))?, l.b("half_day"), l.b("paid"))))
            .collect();
        let away: Vec<(NaiveDate, NaiveDate)> =
            travel.iter().filter(|l| l.s("user_id") == uid).filter_map(|l| Some((date(&l.s("from_day"))?, date(&l.s("to_day"))?))).collect();
        let (mut codes, mut over, mut late) = (Vec::with_capacity(days as usize), 0, 0);
        for i in 0..days {
            let d = first + chrono::Duration::days(i as i64);
            let k = (uid.clone(), d.to_string());
            let on_leave = mine.iter().find(|(a, b, ..)| *a <= d && d <= *b).map(|(_, _, half, paid)| (*half, *paid));
            let off = match roster.get(&k).map(String::as_str) {
                Some("off") => Some("O"),
                Some(_) => None,
                None if holidays.contains(&k.1) => Some("F"),
                None if d.weekday() == chrono::Weekday::Sun => Some("O"),
                None => None,
            };
            let code = if d < joined || left.is_some_and(|l| d > l) {
                "-"
            } else if let Some(m) = marks.get(&k) {
                over += m.i("overtime_min");
                late += i64::from(m.i("late_min") > 0);
                match (m.s("status").as_str(), on_leave) {
                    ("half_day", Some((_, true))) => "HL",
                    ("half_day", Some((_, false))) => "HU",
                    ("half_day", None) => "H",
                    ("absent", _) => "A",
                    ("on_duty", _) => "D",
                    _ => "P",
                }
            } else if let (Some((half, paid)), None) = (on_leave, off) {
                match (half, paid) {
                    (false, true) => "L",
                    (false, false) => "U",
                    (true, true) => "HL",
                    (true, false) => "HU",
                }
            } else if away.iter().any(|(a, b)| *a <= d && d <= *b) {
                "D"
            } else if let Some(o) = off {
                o
            } else if d < now {
                "N"
            } else {
                ""
            };
            codes.push(code);
        }
        out.rows.insert(uid.clone(), codes);
        out.overtime_min.insert(uid.clone(), over);
        out.late.insert(uid, late);
    }
    Ok(out)
}

/// Counts from a row of day codes.
#[derive(Debug, Default, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub present: f64,
    pub leave: f64,
    pub unpaid_leave: f64,
    pub absent: f64,
    pub off: f64,
    pub unmarked: f64,
    pub employed: f64,
    /// Days without pay: unpaid leave, absences and unpaid halves (and unmarked days when the hospital says so).
    pub unpaid: f64,
}

pub fn totals(codes: &[&str], unmarked_absent: bool) -> Totals {
    let mut t = Totals::default();
    for c in codes {
        if *c != "-" {
            t.employed += 1.0;
        }
        match *c {
            "P" | "D" => t.present += 1.0,
            "H" => {
                t.present += 0.5;
                t.absent += 0.5;
            }
            "HL" => {
                t.present += 0.5;
                t.leave += 0.5;
            }
            "HU" => {
                t.present += 0.5;
                t.unpaid_leave += 0.5;
            }
            "A" => t.absent += 1.0,
            "L" => t.leave += 1.0,
            "U" => t.unpaid_leave += 1.0,
            "O" | "F" => t.off += 1.0,
            "N" => t.unmarked += 1.0,
            _ => {}
        }
    }
    t.unpaid = t.unpaid_leave + t.absent + if unmarked_absent { t.unmarked } else { 0.0 };
    t
}

// ---------------- leave balances ----------------

/// Each leave type with this person's allowance, days used, days waiting for a decision and days left in `year`.
pub async fn balances(q: &Tx<'_>, user_id: &str, year: i32) -> ApiResult<Vec<Value>> {
    let rows = q
        .rows(
            r#"SELECT t.code, t.name, t.paid, t.needs_balance AS "needsBalance", t.encashable, t.max_at_once::float AS "maxAtOnce",
                      (COALESCE(a.days, 0) + COALESCE((SELECT sum(j.days) FROM hr_leave_adjustment j
                          WHERE j.user_id = $1::uuid AND j.leave_type = t.code AND j.year = $2::int), 0))::float AS allowed,
                      COALESCE((SELECT sum(r.days) FROM hr_leave_request r WHERE r.user_id = $1::uuid AND r.leave_type = t.code
                          AND r.status = 'approved' AND extract(year FROM r.from_day)::int = $2::int), 0)::float AS used,
                      COALESCE((SELECT sum(r.days) FROM hr_leave_request r WHERE r.user_id = $1::uuid AND r.leave_type = t.code
                          AND r.status = 'pending' AND extract(year FROM r.from_day)::int = $2::int), 0)::float AS pending
                 FROM hr_leave_type t LEFT JOIN hr_leave_allocation a ON a.leave_type = t.code AND a.user_id = $1::uuid AND a.year = $2::int
                WHERE t.active ORDER BY t.sort, t.name"#,
            &p![user_id, year],
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|mut r| {
            let left = r.f("allowed").unwrap_or(0.0) - r.f("used").unwrap_or(0.0) - r.f("pending").unwrap_or(0.0);
            r["left"] = json!(left);
            r
        })
        .collect())
}

// ---------------- checklists ----------------

/// Give a person the joining or leaving checklist. A step owned by a section goes to that section as a task;
/// when the section finishes the task the step counts as done.
pub async fn start_checklist(q: &Tx<'_>, ctx: &Ctx, user_id: &str, name: &str, kind: &str) -> ApiResult<usize> {
    let steps = q.rows("SELECT title, owner_code FROM hr_checklist_template WHERE kind = $1 AND active ORDER BY sort, title", &p![kind]).await?;
    let mut made = 0;
    for s in steps {
        let (title, owner) = (s.s("title"), s.os("owner_code"));
        if q.opt("SELECT 1 AS x FROM hr_checklist_item WHERE user_id = $1 AND kind = $2 AND title = $3", &p![user_id, kind, &title]).await?.is_some() {
            continue;
        }
        let task = match owner.as_deref().filter(|c| mohan_core::catalog::is_subdivision_code(c)) {
            Some(code) => Some(
                insert_task(q, ctx, NewTask {
                    origin_code: HR_UNIT,
                    target_code: code,
                    title: format!("{}: {title} — {name}", if kind == "joining" { "New staff" } else { "Staff leaving" }),
                    priority: "routine",
                    subject: None,
                })
                .await?,
            ),
            None => None,
        };
        q.exec("INSERT INTO hr_checklist_item (user_id, kind, title, owner_code, task_id) VALUES ($1,$2,$3,$4,$5)", &p![user_id, kind, &title, owner, task]).await?;
        made += 1;
    }
    Ok(made)
}

// ---------------- pay settings ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct PaySettings {
    /// Deduct income tax each month (needs the year's tax bands).
    pub deduct_tax: bool,
    /// Paise taken off yearly income before tax.
    pub standard_deduction: i64,
    pub cess_pct: f64,
    /// Overtime is paid at this many times the hourly basic; 0 = overtime is recorded but not paid.
    pub overtime_times: f64,
    pub gratuity_min_years: u32,
    pub gratuity_days_per_year: f64,
    /// Treat a past working day with no attendance mark as absent (only for hospitals where everyone checks in).
    pub unmarked_absent: bool,
}

impl Default for PaySettings {
    fn default() -> Self {
        PaySettings { deduct_tax: false, standard_deduction: 0, cess_pct: 0.0, overtime_times: 0.0, gratuity_min_years: 5, gratuity_days_per_year: 15.0, unmarked_absent: false }
    }
}

pub async fn pay_settings(q: &Tx<'_>, ctx: &Ctx) -> ApiResult<PaySettings> {
    Ok(q.opt("SELECT value FROM hr_setting WHERE facility_id = $1 AND key = 'payroll'", &p![&ctx.facility_id])
        .await?
        .and_then(|r| serde_json::from_value(r["value"].clone()).ok())
        .unwrap_or_default())
}

/// Give one person the year's leave allowance (part of a year for someone who joined during it) and carry
/// forward what the leave rules allow from the year before. Safe to run again: what exists is left alone.
pub async fn allocate_leave(q: &Tx<'_>, ctx: &Ctx, user_id: &str, joined: NaiveDate, year: i32) -> ApiResult<usize> {
    let types = q.rows("SELECT code, days_per_year::float AS d, carry_max::float AS c FROM hr_leave_type WHERE active", &[]).await?;
    let before = balances(q, user_id, year - 1).await?;
    let mut made = 0;
    for t in types {
        let code = t.s("code");
        let days = mohan_core::hr::prorated_allowance(t.f("d").unwrap_or(0.0), joined, year);
        if days > 0.0 {
            made += q
                .exec(
                    "INSERT INTO hr_leave_allocation (user_id, leave_type, year, days, created_by) VALUES ($1,$2,$3::int,$4::numeric,$5) ON CONFLICT DO NOTHING",
                    &p![user_id, &code, year, days, &ctx.user.id],
                )
                .await? as usize;
        }
        // Last year's unused days are carried once that year is over, not while it is still running.
        if year > today().year() {
            continue;
        }
        let carry = t.f("c").unwrap_or(0.0);
        let left = before.iter().find(|b| b.s("code") == code).and_then(|b| b.f("left")).unwrap_or(0.0).min(carry);
        if left > 0.0
            && q.opt("SELECT 1 AS x FROM hr_leave_adjustment WHERE user_id = $1 AND leave_type = $2 AND year = $3::int AND kind = 'carry_forward'", &p![user_id, &code, year]).await?.is_none()
        {
            q.exec(
                "INSERT INTO hr_leave_adjustment (user_id, leave_type, year, days, kind, note, created_by) VALUES ($1,$2,$3::int,$4::numeric,'carry_forward',$5,$6)",
                &p![user_id, &code, year, left, format!("Carried forward from {}", year - 1), &ctx.user.id],
            )
            .await?;
            made += 1;
        }
    }
    Ok(made)
}

/// Make sure the person has this year's (or next year's) leave allowance. It is given the first time it is
/// needed, so nobody has to run a yearly allocation before staff can ask for leave.
pub async fn ensure_leave_year(q: &Tx<'_>, ctx: &Ctx, user_id: &str, year: i32) -> ApiResult<()> {
    let now = today().year();
    if year != now && year != now + 1 {
        return Ok(());
    }
    let Some(e) = q.opt("SELECT joined_on FROM hr_employee WHERE user_id = $1 AND facility_id = $2 AND status <> 'left'", &p![user_id, &ctx.facility_id]).await? else {
        return Ok(());
    };
    let joined = NaiveDate::parse_from_str(&e.s("joined_on"), "%Y-%m-%d").unwrap_or_else(|_| today());
    allocate_leave(q, ctx, user_id, joined, year).await.map(|_| ())
}
