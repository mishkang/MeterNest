use serde_json::Value;

pub fn quota_sample(quota: &Value, minutes: f64) -> Option<(&Value, f64)> {
    let window = quota["windows"]
        .as_array()?
        .iter()
        .find(|w| w["windowDurationMins"].as_f64() == Some(minutes))?;
    let percent = window["remainingPercent"].as_f64()?;
    (0.0..=100.0)
        .contains(&percent)
        .then_some((window, percent))
}

pub fn pool_percent(accounts: &[Value]) -> String {
    let total = accounts
        .iter()
        .filter_map(|account| {
            let quota = &account["quota"];
            let weekly = quota_sample(quota, 10080.0).map(|(_, percent)| percent);
            if weekly == Some(0.0) {
                return Some(0.0);
            }
            quota_sample(quota, 300.0)
                .map(|(_, percent)| percent)
                .or(weekly)
        })
        .reduce(|sum, percent| sum + percent);
    total
        .map(|value| format!("{}%", value.round()))
        .unwrap_or_else(|| "--".into())
}

pub fn points(accounts: &[Value]) -> Option<f64> {
    accounts
        .iter()
        .filter_map(|row| row["balance"].as_f64())
        .reduce(|a, b| a + b)
}
