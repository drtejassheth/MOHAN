//! HR and payroll rules shared by the server and the screens: leave days, attendance marks, pay calculation,
//! income-tax estimate, gratuity and appraisal scores.
//!
//! The feature set is modelled on Frappe HRMS (GPL-3.0); everything here is MOHAN's own code.
//! Money is in paise. Rates and limits are data (salary components, tax slabs), not constants in this file —
//! the values MOHAN seeds are EXAMPLES that the hospital's accounts office must confirm before real use.
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

// ---------------- dates ----------------

/// "2026-12" → (first day, days in the month).
pub fn month_bounds(month: &str) -> Option<(NaiveDate, u32)> {
    let (y, m) = month.split_once('-')?;
    let (y, m): (i32, u32) = (y.parse().ok()?, m.parse().ok()?);
    if y < 2000 || y > 2100 || m.to_string().len() > 2 || month.len() != 7 {
        return None;
    }
    let first = NaiveDate::from_ymd_opt(y, m, 1)?;
    let next = if m == 12 { NaiveDate::from_ymd_opt(y + 1, 1, 1)? } else { NaiveDate::from_ymd_opt(y, m + 1, 1)? };
    Some((first, (next - first).num_days() as u32))
}

pub fn month_of(d: NaiveDate) -> String {
    format!("{:04}-{:02}", d.year(), d.month())
}

/// Indian financial year (April to March) a day falls in: 2026-12-21 → "2026-27".
pub fn financial_year(d: NaiveDate) -> String {
    let start = if d.month() >= 4 { d.year() } else { d.year() - 1 };
    format!("{}-{:02}", start, (start + 1) % 100)
}

/// Whole years of service, counting a final part-year of six months or more as a year (gratuity practice).
pub fn service_years(joined: NaiveDate, last: NaiveDate) -> u32 {
    if last < joined {
        return 0;
    }
    let mut months = (last.year() - joined.year()) * 12 + last.month() as i32 - joined.month() as i32;
    if last.day() < joined.day() {
        months -= 1;
    }
    let months = months.max(0) as u32;
    months / 12 + u32::from(months % 12 >= 6)
}

pub fn employee_no(seq: i64) -> String {
    format!("EMP-{seq:04}")
}

// ---------------- leave ----------------

/// Days of leave a request uses: every day from `from` to `to` that is a working day for this person
/// (`non_working` says which days are holidays or rostered off). A half-day request is one day long and uses 0.5.
pub fn leave_days(from: NaiveDate, to: NaiveDate, half_day: bool, non_working: impl Fn(NaiveDate) -> bool) -> f64 {
    if to < from {
        return 0.0;
    }
    let mut n = 0.0;
    let mut d = from;
    while d <= to {
        if !non_working(d) {
            n += 1.0;
        }
        let Some(next) = d.succ_opt() else { break };
        d = next;
    }
    if half_day && n > 0.0 { 0.5 } else { n }
}

/// A year's allowance for someone who joined part-way through that year, to the nearest half day.
pub fn prorated_allowance(days_per_year: f64, joined: NaiveDate, year: i32) -> f64 {
    if joined.year() > year {
        return 0.0;
    }
    if joined.year() < year {
        return days_per_year;
    }
    let months_left = 13 - joined.month() as i32 - i32::from(joined.day() > 15);
    ((days_per_year * months_left.max(0) as f64 / 12.0) * 2.0).round() / 2.0
}

// ---------------- attendance ----------------

/// A rostered shift's hours, in minutes from midnight. A night shift ends before it starts (20:00–08:00).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShiftWindow {
    pub start_min: i32,
    pub end_min: i32,
    pub grace_min: i32,
}

impl ShiftWindow {
    pub fn length(&self) -> i32 {
        let l = self.end_min - self.start_min;
        if l <= 0 { l + 1440 } else { l }
    }
}

/// The hours MOHAN assumes for a shift until the hospital sets its own.
pub fn default_shift(shift: &str) -> Option<ShiftWindow> {
    match shift {
        "morning" => Some(ShiftWindow { start_min: 8 * 60, end_min: 14 * 60, grace_min: 10 }),
        "evening" => Some(ShiftWindow { start_min: 14 * 60, end_min: 20 * 60, grace_min: 10 }),
        "night" => Some(ShiftWindow { start_min: 20 * 60, end_min: 8 * 60, grace_min: 10 }),
        _ => None, // on call / off: no fixed hours
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayMark {
    /// present | half_day
    pub status: &'static str,
    pub late_min: i32,
    pub early_min: i32,
    pub worked_min: i32,
    pub overtime_min: i32,
}

/// What a day's check-in and check-out amount to. Times are minutes from the shift day's midnight, so a
/// check-out the next morning is more than 1440. Without a check-out the person is taken as present so far.
pub fn mark_day(shift: Option<ShiftWindow>, in_min: i32, out_min: Option<i32>) -> DayMark {
    let worked = out_min.map(|o| (o - in_min).max(0)).unwrap_or(0);
    let Some(s) = shift else {
        // No fixed hours: under four hours counts as a half day.
        let status = if out_min.is_some() && worked < 240 { "half_day" } else { "present" };
        return DayMark { status, late_min: 0, early_min: 0, worked_min: worked, overtime_min: 0 };
    };
    let len = s.length();
    let late = (in_min - s.start_min - s.grace_min).max(0);
    let late = if late > 0 { in_min - s.start_min } else { 0 };
    let end = s.start_min + len;
    let early = out_min.map(|o| (end - o - s.grace_min).max(0)).map(|e| if e > 0 { end - out_min.unwrap_or(end) } else { 0 }).unwrap_or(0);
    let over = out_min.map(|_| worked - len).filter(|o| *o >= 30).unwrap_or(0);
    let status = if out_min.is_some() && worked * 2 < len { "half_day" } else { "present" };
    DayMark { status, late_min: late, early_min: early, worked_min: worked, overtime_min: over }
}

// ---------------- pay ----------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayKind {
    Earning,
    Deduction,
    /// Paid by the hospital on top of the salary (employer's provident fund share and the like).
    Employer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayCalc {
    /// `value` is an amount in paise a month.
    Fixed,
    /// `value` is a percentage of basic pay.
    PctBasic,
    /// `value` is a percentage of gross pay (deductions and employer contributions only).
    PctGross,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayComponent {
    pub code: String,
    pub name: String,
    pub kind: PayKind,
    pub calc: PayCalc,
    pub value: f64,
    /// The most this component can come to in a month, in paise.
    #[serde(default)]
    pub cap: Option<i64>,
    /// Applies only to people whose full-month gross pay is at most this (paise).
    #[serde(default)]
    pub gross_limit: Option<i64>,
    /// Counts towards taxable income (earnings only).
    #[serde(default = "yes")]
    pub taxable: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayLine {
    pub code: String,
    pub name: String,
    pub kind: PayKind,
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pay {
    pub basic: i64,
    pub gross: i64,
    pub deductions: i64,
    pub employer: i64,
    pub net: i64,
    /// What a full month's taxable earnings would be (for the yearly tax estimate).
    pub taxable_month: i64,
    pub lines: Vec<PayLine>,
}

/// Worked-out amounts are paid in whole rupees.
fn whole(paise: f64) -> i64 {
    (paise / 100.0).round() as i64 * 100
}

fn pct(amount: i64, percent: f64) -> i64 {
    whole(amount as f64 * percent / 100.0)
}

fn earning(c: &PayComponent, basic: i64, factor: f64) -> i64 {
    let a = match c.calc {
        PayCalc::Fixed => whole(c.value * factor),
        // A percentage of gross would be circular for an earning; it is read as a percentage of basic.
        PayCalc::PctBasic | PayCalc::PctGross => pct(basic, c.value),
    };
    c.cap.map_or(a, |cap| a.min(cap)).max(0)
}

/// One person's pay for a month.
///
/// `basic_month` is the full month's basic pay; `paid_days / month_days` scales basic and the earnings for
/// days not worked or not employed. Fixed deductions (professional tax and the like) are not scaled.
/// `extras` are one-off lines for this month (bonus, reimbursement, advance recovery, tax): added as they are.
pub fn compute_pay(basic_month: i64, components: &[PayComponent], paid_days: f64, month_days: f64, extras: &[PayLine]) -> Pay {
    let factor = if month_days > 0.0 { (paid_days / month_days).clamp(0.0, 1.0) } else { 0.0 };
    let basic = whole(basic_month as f64 * factor);
    let mut lines = vec![PayLine { code: "BASIC".into(), name: "Basic pay".into(), kind: PayKind::Earning, amount: basic }];
    let (mut gross, mut full_gross, mut taxable_month) = (basic, basic_month, basic_month);
    for c in components.iter().filter(|c| c.kind == PayKind::Earning) {
        let a = earning(c, basic, factor);
        let full = earning(c, basic_month, 1.0);
        full_gross += full;
        if c.taxable {
            taxable_month += full;
        }
        if a > 0 {
            gross += a;
            lines.push(PayLine { code: c.code.clone(), name: c.name.clone(), kind: PayKind::Earning, amount: a });
        }
    }
    for x in extras.iter().filter(|x| x.kind == PayKind::Earning && x.amount > 0) {
        gross += x.amount;
        lines.push(x.clone());
    }
    let (mut deductions, mut employer) = (0, 0);
    for c in components.iter().filter(|c| c.kind != PayKind::Earning) {
        if c.gross_limit.is_some_and(|l| full_gross > l) {
            continue;
        }
        let a = match c.calc {
            PayCalc::Fixed => c.value.round() as i64,
            PayCalc::PctBasic => pct(basic, c.value),
            PayCalc::PctGross => pct(gross, c.value),
        };
        let a = c.cap.map_or(a, |cap| a.min(cap)).max(0);
        if a == 0 || gross == 0 {
            continue;
        }
        if c.kind == PayKind::Deduction {
            deductions += a;
        } else {
            employer += a;
        }
        lines.push(PayLine { code: c.code.clone(), name: c.name.clone(), kind: c.kind, amount: a });
    }
    for x in extras.iter().filter(|x| x.kind == PayKind::Deduction && x.amount > 0) {
        deductions += x.amount;
        lines.push(x.clone());
    }
    Pay { basic, gross, deductions, employer, net: gross - deductions, taxable_month, lines }
}

/// One band of an income-tax table: income above `from` up to `to` (no upper end when `None`) is taxed at `rate` %.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxSlab {
    pub from: i64,
    #[serde(default)]
    pub to: Option<i64>,
    pub rate: f64,
}

/// Income tax for a year on `taxable` paise, plus `cess_pct` % on the tax. An estimate for monthly deduction,
/// not a tax computation: surcharge, rebates and regime choices are left to the accounts office.
pub fn income_tax(taxable: i64, slabs: &[TaxSlab], cess_pct: f64) -> i64 {
    let mut tax = 0.0;
    for s in slabs {
        let top = s.to.unwrap_or(i64::MAX).min(taxable);
        if top > s.from {
            tax += (top - s.from) as f64 * s.rate / 100.0;
        }
    }
    (tax * (1.0 + cess_pct / 100.0)).round() as i64
}

/// Monthly tax to deduct: the year's estimate on twelve months of this pay, less the standard deduction and
/// what the person has declared as exempt, spread over twelve months.
pub fn monthly_tax(taxable_month: i64, standard_deduction: i64, declared_exempt: i64, slabs: &[TaxSlab], cess_pct: f64) -> i64 {
    let yearly = (taxable_month * 12 - standard_deduction - declared_exempt).max(0);
    whole(income_tax(yearly, slabs, cess_pct) as f64 / 12.0)
}

/// Gratuity on leaving: `days_per_year` days of the last basic pay for each year of service (a 26-day month),
/// once the person has served `min_years`. The usual Indian rule is 15 days a year after 5 years.
pub fn gratuity(last_basic_month: i64, years: u32, min_years: u32, days_per_year: f64) -> i64 {
    if years < min_years {
        return 0;
    }
    whole(last_basic_month as f64 * days_per_year / 26.0 * years as f64)
}

/// Pay for unused leave on leaving: one day's basic (a 30-day month) for each day.
pub fn leave_encashment(basic_month: i64, days: f64) -> i64 {
    whole(basic_month as f64 / 30.0 * days.max(0.0))
}

// ---------------- appraisal ----------------

/// Overall score from goals as (weight, score): the weighted average of the goals that have a score.
pub fn weighted_score(goals: &[(f64, Option<f64>)]) -> Option<f64> {
    let (mut sum, mut w) = (0.0, 0.0);
    for (weight, score) in goals {
        if let Some(s) = score {
            let wt = if *weight > 0.0 { *weight } else { 1.0 };
            sum += s * wt;
            w += wt;
        }
    }
    (w > 0.0).then(|| (sum / w * 100.0).round() / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }
    fn comp(code: &str, kind: PayKind, calc: PayCalc, value: f64, cap: Option<i64>, gross_limit: Option<i64>) -> PayComponent {
        PayComponent { code: code.into(), name: code.into(), kind, calc, value, cap, gross_limit, taxable: true }
    }

    #[test]
    fn months_and_years() {
        assert_eq!(month_bounds("2026-02"), Some((d("2026-02-01"), 28)));
        assert_eq!(month_bounds("2028-02").unwrap().1, 29);
        assert_eq!(month_bounds("2026-12").unwrap().1, 31);
        assert!(month_bounds("2026-13").is_none() && month_bounds("26-1").is_none() && month_bounds("2026-1").is_none());
        assert_eq!(financial_year(d("2026-12-21")), "2026-27");
        assert_eq!(financial_year(d("2027-03-31")), "2026-27");
        assert_eq!(financial_year(d("2027-04-01")), "2027-28");
        assert_eq!(service_years(d("2020-01-10"), d("2026-01-09")), 6); // 5 years 11 months → 6
        assert_eq!(service_years(d("2020-01-10"), d("2025-06-09")), 5); // 5 years 4 months → 5
        assert_eq!(service_years(d("2026-01-10"), d("2026-03-01")), 0);
        assert_eq!(employee_no(7), "EMP-0007");
    }

    #[test]
    fn leave_counts_working_days_only() {
        let sunday = |x: NaiveDate| x.weekday() == chrono::Weekday::Sun;
        assert_eq!(leave_days(d("2026-12-21"), d("2026-12-21"), false, sunday), 1.0);
        assert_eq!(leave_days(d("2026-12-21"), d("2026-12-21"), true, sunday), 0.5);
        assert_eq!(leave_days(d("2026-12-21"), d("2026-12-28"), false, sunday), 7.0); // Mon to Mon, one Sunday
        assert_eq!(leave_days(d("2026-12-27"), d("2026-12-27"), false, sunday), 0.0); // a Sunday alone
        assert_eq!(leave_days(d("2026-12-22"), d("2026-12-21"), false, sunday), 0.0);
        assert_eq!(prorated_allowance(12.0, d("2025-06-01"), 2026), 12.0);
        assert_eq!(prorated_allowance(12.0, d("2026-07-01"), 2026), 6.0);
        assert_eq!(prorated_allowance(12.0, d("2026-07-20"), 2026), 5.0);
        assert_eq!(prorated_allowance(15.0, d("2026-12-01"), 2026), 1.5); // 1.25 → nearest half
        assert_eq!(prorated_allowance(12.0, d("2027-01-01"), 2026), 0.0);
    }

    #[test]
    fn attendance_marks() {
        let m = default_shift("morning");
        assert_eq!(mark_day(m, 8 * 60 + 5, Some(14 * 60)).status, "present");
        assert_eq!(mark_day(m, 8 * 60 + 5, Some(14 * 60)).late_min, 0, "within grace");
        let late = mark_day(m, 8 * 60 + 25, Some(14 * 60));
        assert_eq!((late.status, late.late_min), ("present", 25));
        let half = mark_day(m, 8 * 60, Some(10 * 60 + 30));
        assert_eq!((half.status, half.early_min), ("half_day", 210));
        assert_eq!(mark_day(m, 8 * 60, Some(16 * 60)).overtime_min, 120);
        assert_eq!(mark_day(m, 8 * 60, Some(14 * 60 + 20)).overtime_min, 0, "under half an hour is not overtime");
        assert_eq!(mark_day(m, 8 * 60, None).status, "present");
        // Night shift: in at 20:00, out at 08:00 the next morning.
        let n = mark_day(default_shift("night"), 20 * 60, Some(24 * 60 + 8 * 60));
        assert_eq!((n.status, n.worked_min, n.early_min, n.overtime_min), ("present", 720, 0, 0));
        assert_eq!(mark_day(None, 9 * 60, Some(11 * 60)).status, "half_day");
        assert_eq!(mark_day(None, 9 * 60, Some(17 * 60)).status, "present");
        assert!(default_shift("on_call").is_none());
    }

    #[test]
    fn pay_for_a_full_and_a_part_month() {
        let comps = vec![
            comp("HRA", PayKind::Earning, PayCalc::PctBasic, 40.0, None, None),
            comp("CONV", PayKind::Earning, PayCalc::Fixed, 160_000.0, None, None),
            comp("PF", PayKind::Deduction, PayCalc::PctBasic, 12.0, Some(180_000), None),
            comp("ESI", PayKind::Deduction, PayCalc::PctGross, 0.75, None, Some(2_100_000)),
            comp("PT", PayKind::Deduction, PayCalc::Fixed, 20_000.0, None, None),
            comp("PF_ER", PayKind::Employer, PayCalc::PctBasic, 12.0, Some(180_000), None),
        ];
        // Basic ₹30,000: HRA 12,000 + conveyance 1,600 = gross 43,600. PF capped at 1,800; ESI not due (gross over 21,000).
        let p = compute_pay(3_000_000, &comps, 31.0, 31.0, &[]);
        assert_eq!((p.basic, p.gross, p.deductions, p.employer, p.net), (3_000_000, 4_360_000, 200_000, 180_000, 4_160_000));
        assert!(p.lines.iter().all(|l| l.code != "ESI"));
        assert_eq!(p.taxable_month, 4_360_000);
        // Basic ₹10,000: gross 15,600, so ESI applies (0.75 % = 117); PF 12 % = 1,200.
        let low = compute_pay(1_000_000, &comps, 30.0, 30.0, &[]);
        assert_eq!(low.gross, 1_560_000);
        assert_eq!(low.lines.iter().find(|l| l.code == "ESI").unwrap().amount, 11_700);
        assert_eq!(low.deductions, 120_000 + 11_700 + 20_000);
        // Half a month: basic and earnings halve, professional tax does not.
        let half = compute_pay(3_000_000, &comps, 15.0, 30.0, &[]);
        assert_eq!((half.basic, half.gross), (1_500_000, 1_500_000 + 600_000 + 80_000));
        assert_eq!(half.lines.iter().find(|l| l.code == "PT").unwrap().amount, 20_000);
        assert_eq!(half.taxable_month, 4_360_000, "the tax estimate uses a full month");
        // One-off lines: a bonus and an advance recovery.
        let extras = vec![
            PayLine { code: "BONUS".into(), name: "Bonus".into(), kind: PayKind::Earning, amount: 500_000 },
            PayLine { code: "ADV".into(), name: "Advance recovery".into(), kind: PayKind::Deduction, amount: 100_000 },
        ];
        let x = compute_pay(3_000_000, &comps, 31.0, 31.0, &extras);
        assert_eq!((x.gross, x.net), (4_860_000, 4_860_000 - 200_000 - 100_000));
        // Nothing worked: nothing paid, nothing deducted.
        let none = compute_pay(3_000_000, &comps, 0.0, 30.0, &[]);
        assert_eq!((none.gross, none.deductions, none.net), (0, 0, 0));
    }

    #[test]
    fn tax_gratuity_and_scores() {
        let slabs = [
            TaxSlab { from: 0, to: Some(40_000_000), rate: 0.0 },
            TaxSlab { from: 40_000_000, to: Some(80_000_000), rate: 5.0 },
            TaxSlab { from: 80_000_000, to: None, rate: 10.0 },
        ];
        assert_eq!(income_tax(30_000_000, &slabs, 4.0), 0);
        assert_eq!(income_tax(60_000_000, &slabs, 0.0), 1_000_000); // 5 % of ₹2,00,000
        assert_eq!(income_tax(100_000_000, &slabs, 4.0), ((2_000_000.0 + 2_000_000.0) * 1.04_f64).round() as i64);
        // ₹50,000 a month = ₹6,00,000 a year, less ₹75,000 and ₹25,000 declared = ₹5,00,000 → 5 % of ₹1,00,000 = ₹5,000 → ₹417 a month.
        assert_eq!(monthly_tax(5_000_000, 7_500_000, 2_500_000, &slabs, 0.0), 41_700);
        assert_eq!(monthly_tax(2_000_000, 7_500_000, 0, &slabs, 4.0), 0);
        assert_eq!(gratuity(2_600_000, 4, 5, 15.0), 0);
        assert_eq!(gratuity(2_600_000, 10, 5, 15.0), 15_000_000); // ₹26,000 × 15/26 × 10
        assert_eq!(leave_encashment(3_000_000, 10.0), 1_000_000);
        assert_eq!(weighted_score(&[(60.0, Some(4.0)), (40.0, Some(3.0))]), Some(3.6));
        assert_eq!(weighted_score(&[(60.0, Some(4.0)), (40.0, None)]), Some(4.0));
        assert_eq!(weighted_score(&[(60.0, None)]), None);
    }
}
