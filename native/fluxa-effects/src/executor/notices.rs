use super::*;
use crate::notices;
use fluxa_core::notifications::notifications_allowed;

const FIRST_CHECK: Duration = Duration::from_secs(20);
const RECHECK: Duration = Duration::from_secs(6 * 60 * 60);

impl EffectExecutor {
    fn notice_prefs(&self) -> Result<Value, String> {
        let profile_id = self
            .current_profile_id()?
            .unwrap_or_else(|| "guest".to_owned());
        Ok(self.profile_prefs(&profile_id)?.unwrap_or(Value::Null))
    }

    pub(super) fn notify_download(&self, payload: &Value) -> Result<Value, String> {
        let prefs = self.notice_prefs()?;
        if notifications_allowed(Some(&prefs)) {
            notices::send(&json!({
                "type": "download",
                "language": prefs["language"],
                "item": payload,
            }));
        }
        Ok(Value::Null)
    }

    pub(super) fn apply_notifications_setting(&self) -> Result<(), String> {
        let allowed = notifications_allowed(Some(&self.notice_prefs()?));
        notices::send(&json!({"type": "allowed", "allowed": allowed}));
        let executor = self.clone();
        super::spawn(async move { executor.refresh_release_notices().await });
        Ok(())
    }

    pub(super) async fn refresh_release_notices(&self) {
        if !notices::schedules_releases() {
            return;
        }
        if let Err(error) = self.plan_release_notices().await {
            crate::log!("[fluxa-native] episode notices could not be planned: {error}");
        }
    }

    async fn plan_release_notices(&self) -> Result<(), String> {
        let prefs = self.notice_prefs()?;
        if !notifications_allowed(Some(&prefs)) {
            notices::send(&json!({"type": "releases", "items": []}));
            return Ok(());
        }
        let (profile_id, profile, _) = self.active_profile()?;
        let today = jiff::Timestamp::now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let mut items = Vec::new();
        for month in [today, today.last_of_month().tomorrow().unwrap_or(today)] {
            let read = self
                .read_calendar_month(&json!({
                    "profileId": profile_id,
                    "profile": profile,
                    "year": month.year(),
                    "month": month.month(),
                }))
                .await?;
            for list in ["items", "localItems", "externalItems"] {
                items.extend(read[list].as_array().into_iter().flatten().cloned());
            }
        }
        let planned = core_value(
            "episodeReleaseNotices",
            json!({"nowMs": crate::now_ms(), "items": items}),
        );
        if let Some(planned) = planned.filter(|list| list.as_array().is_some_and(|l| !l.is_empty()))
        {
            notices::send(&json!({
                "type": "releases",
                "language": prefs["language"],
                "items": planned,
            }));
        }
        Ok(())
    }

    pub(crate) fn watch_release_notices(&self) {
        if !notices::schedules_releases() {
            return;
        }
        let executor = self.clone();
        super::spawn(async move {
            super::sleep(FIRST_CHECK).await;
            loop {
                executor.refresh_release_notices().await;
                super::sleep(RECHECK).await;
            }
        });
    }
}
