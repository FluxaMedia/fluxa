use super::*;

pub(super) fn flag(profile: &Value, key: &str) -> bool {
    profile.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(super) fn unlock(state: &mut RendererState, storage: &Storage, prompt: PinPrompt) {
    let Some(model) = state.profiles.as_mut() else {
        return;
    };
    match prompt.purpose {
        PinPurpose::Enter => activate(state, storage, &prompt.profile_id),
        PinPurpose::Edit => {
            let profile = model.profile(&prompt.profile_id).cloned();
            model.open_form(profile.as_ref());
            state.edit_pin = Some((prompt.profile_id, prompt.pin));
        }
        PinPurpose::Delete => model.confirm_delete = Some(prompt.profile_id),
    }
}

pub(super) fn offline_check(storage: &Storage, prompt: &PinPrompt) -> Result<(), PinFailure> {
    let mut profiles = stored_profiles(storage);
    let Some(stored) = profiles
        .iter_mut()
        .find(|profile| profile.get("id").and_then(Value::as_str) == Some(&prompt.profile_id))
    else {
        return Err(PinFailure::Unavailable);
    };
    let Some(result) = core_value(
        "nuvioPinOffline",
        json!({
            "profile": stored.clone(),
            "pin": prompt.pin,
            "now": jiff::Timestamp::now().as_second(),
        }),
    ) else {
        return Err(PinFailure::Unavailable);
    };
    if let Some(next) = result.get("profile") {
        *stored = next.clone();
        write(storage, "profiles", &Value::Array(profiles));
    }
    let retry_after = result
        .get("retryAfter")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    match result.get("outcome").and_then(Value::as_str) {
        Some("unlocked") => Ok(()),
        Some("incorrect") => Err(PinFailure::Incorrect),
        Some("locked") => Err(PinFailure::Locked(retry_after)),
        _ => Err(PinFailure::Unavailable),
    }
}

pub(crate) fn poll_pin(state: &mut RendererState) {
    poll_pin_change(state);
    let Some(job) = state.pin_job.as_ref() else {
        return;
    };
    let Ok(outcome) = job.receiver.try_recv() else {
        return;
    };
    let Some(PinJob { prompt, .. }) = state.pin_job.take() else {
        return;
    };
    let Some(storage) = state
        .session
        .as_ref()
        .map(|session| session.storage().clone())
    else {
        return;
    };
    let Some(model) = state.profiles.as_mut() else {
        return;
    };
    model.busy = false;
    let verdict = match outcome {
        Ok(result) if result.get("unlocked").and_then(Value::as_bool) == Some(true) => Ok(()),
        Ok(result) => {
            let wait = result
                .get("retry_after_seconds")
                .and_then(Value::as_u64)
                .unwrap_or_default();
            Err(if wait > 0 {
                PinFailure::Locked(wait)
            } else {
                PinFailure::Incorrect
            })
        }
        Err(reason) if reason == fluxa_effects::NUVIO_OFFLINE => offline_check(&storage, &prompt),
        Err(_) => Err(PinFailure::Incorrect),
    };
    match verdict {
        Ok(()) => unlock(state, &storage, prompt),
        Err(failure) => {
            model.pin_prompt = Some(PinPrompt {
                pin: String::new(),
                error: Some(failure),
                ..prompt
            });
        }
    }
}

pub(super) fn poll_pin_change(state: &mut RendererState) {
    let Some(job) = state.pin_change_job.as_ref() else {
        return;
    };
    let Ok(outcome) = job.receiver.try_recv() else {
        return;
    };
    state.pin_change_job = None;
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let storage = session.storage().clone();
    let Some(model) = state.profiles.as_mut() else {
        return;
    };
    reload(model, &storage);
    if let Err(key) = outcome {
        model.notice = Some(localized(&key, &model.language));
    }
}
