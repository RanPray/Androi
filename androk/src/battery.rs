//! The phone's battery as iOS's AppleSmartBattery. The app sends BatteryManager's readings over the
//! panel socket (and the first one in ANDROI_BATTERY); the registry's properties take the last one,
//! and who asked for the service's general interest gets a notification. After iDroid's
//! kernel/battery.cpp and read_battery in kernel/iokit.cpp (GPL-3.0).

use crate::iokit::V;

/// percent, status (BATTERY_STATUS_*), plugged (0: on battery), present, temperature (0.1 °C),
/// voltage (mV), current (mA, negative while it discharges), charge (mAh, -1 unknown), cycles (-1 unknown).
pub type Report = [i32; 9];
const CHARGING: i32 = 2;
const FULL: i32 = 5;

/// "85 3 0 1 312 4100 -450 4200 120", as the app writes it.
pub fn parse(s: &str) -> Option<Report> {
    let v: Vec<i32> = s.split_whitespace().map(|n| n.parse().ok()).collect::<Option<_>>()?;
    v.try_into().ok()
}

/// Puts a reading over the service's properties.
pub fn overlay(p: &mut V, r: &Report) {
    let [percent, status, plugged, present, temperature, voltage, current, charge, cycles] = *r;
    let percent = percent.clamp(0, 100);
    let n = |v: i32| V::Num(v as i64 as u64, 64);
    // Android tells the charge left, not the capacity: the full charge follows from the percent.
    let full = if charge > 0 && percent > 0 { (charge as i64 * 100 / percent as i64) as i32 } else { 3279 };
    let left = if charge >= 0 { charge } else { full * percent / 100 };
    for (k, v) in [("BatteryInstalled", present != 0), ("ExternalConnected", plugged != 0), ("AppleRawExternalConnected", plugged != 0),
        ("ExternalChargeCapable", plugged != 0), ("IsCharging", status == CHARGING), ("FullyCharged", status == FULL), ("AtCriticalLevel", percent <= 1)] {
        p.set(k, V::Bool(v));
    }
    let mut both = vec![("AppleRawMaxCapacity", full), ("NominalChargeCapacity", full), ("DesignCapacity", full), ("AppleRawCurrentCapacity", left), ("Voltage", voltage)];
    if cycles >= 0 { both.push(("CycleCount", cycles)); }
    let mut data = p.get("BatteryData").cloned().unwrap_or(V::Dict(vec![]));
    for (k, v) in both { p.set(k, n(v)); data.set(k, n(v)); }
    data.set("FullAvailableCapacity", n(full));
    data.set("StateOfCharge", n(percent));
    p.set("BatteryData", data);
    for (k, v) in [("CurrentCapacity", percent), ("Amperage", current), ("InstantAmperage", current), ("Temperature", temperature.saturating_mul(10))] { p.set(k, n(v)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_becomes_the_battery_properties() {
        let r = parse("50 2 1 1 312 4100 900 3000 -1").unwrap();
        let mut p = V::Dict(vec![]);
        overlay(&mut p, &r);
        assert_eq!(p.get("CurrentCapacity"), Some(&V::Num(50, 64)));
        assert_eq!(p.get("IsCharging"), Some(&V::Bool(true)));
        assert_eq!(p.get("AppleRawMaxCapacity"), Some(&V::Num(6000, 64)));
        assert_eq!(p.get("BatteryData").unwrap().get("StateOfCharge"), Some(&V::Num(50, 64)));
        assert!(p.get("CycleCount").is_none());
        assert_eq!(parse("50 2"), None);
    }
}
