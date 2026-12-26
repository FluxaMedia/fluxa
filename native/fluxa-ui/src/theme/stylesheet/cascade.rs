use super::*;

pub(crate) fn base_with(rule: &str, modifiers: &[&str]) -> Style {
    base_read(rule, modifiers, Style::clone)
}

pub(crate) fn base_read<R>(rule: &str, modifiers: &[&str], read: impl FnOnce(&Style) -> R) -> R {
    thread_local! {
        static BASE: std::cell::RefCell<Memo<Style>> = Default::default();
    }
    memoized_read(
        &BASE,
        rule,
        modifiers,
        |sheet| base_in(sheet, rule, modifiers),
        read,
    )
}

pub(super) fn base_in(sheet: &Sheet, rule: &str, modifiers: &[&str]) -> Style {
    let layers = layers(sheet, rule, modifiers);
    let own = scoped::merge(layers.iter().map(|layer| layer.base.vars));
    let _own = scoped::Own::enter(own);
    let mut style = Style::blank();
    for layer in layers {
        apply(&mut style, &layer.base);
    }
    style.vars = own;
    style.transition = chain(sheet, rule)
        .iter()
        .rev()
        .find_map(|rule| rule.transition.as_deref())
        .map_or(0.0, |name| seconds(Some(name)));
    inherit(&mut style);
    style
}

pub(crate) fn color(rule: &str) -> Color32 {
    base_in(&sheet(), rule, &[]).fill
}

pub(super) fn chain<'a>(sheet: &'a Sheet, name: &str) -> Vec<&'a Rule> {
    let mut rules = Vec::new();
    let mut next = Some(canonical(name));
    while let Some(current) = next {
        let Some(rule) = sheet.rules.get(current) else {
            break;
        };
        if rules.len() >= 8 {
            break;
        }
        rules.push(rule);
        next = rule.extends.as_deref();
    }
    rules.reverse();
    rules
}

pub(super) fn kinds<'a>(sheet: &'a Sheet, modifiers: &[&str]) -> Vec<&'a Rule> {
    let universal = chain(sheet, "*");
    universal
        .into_iter()
        .chain(typed(sheet, modifiers))
        .collect()
}

pub(super) fn typed<'a>(sheet: &'a Sheet, modifiers: &[&str]) -> Vec<&'a Rule> {
    modifiers
        .iter()
        .filter(|modifier| modifier.starts_with('<'))
        .flat_map(|modifier| chain(sheet, modifier))
        .collect()
}

fn cascaded<'a>(sheet: &'a Sheet, name: &str, modifiers: &[&str]) -> Vec<&'a Rule> {
    let extra = modifiers.iter().filter(|modifier| {
        !modifier.starts_with('<') && sheet.rules.contains_key(canonical(modifier))
    });
    kinds(sheet, modifiers)
        .into_iter()
        .chain(chain(sheet, name))
        .chain(extra.flat_map(|modifier| chain(sheet, modifier)))
        .collect()
}

pub(super) fn layers<'a>(sheet: &'a Sheet, name: &str, modifiers: &[&str]) -> Vec<&'a Layer> {
    let mut found = Vec::new();
    for rule in cascaded(sheet, name, modifiers) {
        found.push(&rule.layer);
        found.extend(
            rule.media
                .iter()
                .filter(|(query, _)| query.matches())
                .map(|(_, layer)| layer),
        );
        found.extend(
            rule.variants
                .iter()
                .filter(|variant| {
                    variant.query.as_ref().map_or(true, Query::matches)
                        && ancestors_match(variant, false)
                        && variant
                            .modifiers
                            .iter()
                            .all(|wanted| modifier_met(wanted, modifiers))
                })
                .map(|variant| &variant.layer),
        );
    }
    found
}

pub(super) fn stateful<'a>(sheet: &'a Sheet, name: &str, modifiers: &[&str]) -> Vec<&'a Variant> {
    kinds(sheet, modifiers)
        .into_iter()
        .chain(chain(sheet, name))
        .flat_map(|rule| rule.variants.iter())
        .filter(|variant| {
            variant.query.as_ref().map_or(true, Query::matches)
                && ancestors_match(variant, true)
                && variant
                    .modifiers
                    .iter()
                    .all(|wanted| modifier_met(wanted, modifiers))
        })
        .collect()
}

pub(super) fn modifier_met(wanted: &str, present: &[&str]) -> bool {
    match wanted.strip_prefix('!') {
        Some(excluded) => !present.contains(&excluded),
        None => present.contains(&wanted),
    }
}

pub(crate) fn resolve(context: &crate::gfx::Context, rule: &str, id: Id, state: State) -> Style {
    resolve_with(context, rule, id, state, &[])
}

pub(crate) fn resolve_with(
    context: &crate::gfx::Context,
    rule: &str,
    id: Id,
    state: State,
    modifiers: &[&str],
) -> Style {
    thread_local! {
        static PLANS: std::cell::RefCell<Memo<Option<std::rc::Rc<Plan>>>> = Default::default();
    }
    let plan = memoized(&PLANS, rule, modifiers, |sheet| {
        plan_in(sheet, rule, modifiers).map(std::rc::Rc::new)
    });
    resolve_plan(context, &sheet(), plan.as_deref(), id, state)
}

pub(super) struct Plan {
    pub(super) own: u32,
    pub(super) base: Style,
    pub(super) derive: bool,
    pub(super) disabled: Vec<Patch>,
    pub(super) duration: f32,
    pub(super) easing: crate::theme::motion::Ease,
    pub(super) stages: [Vec<Patch>; 4],
    pub(super) variants: Vec<Variant>,
    pub(super) animation: Option<Animation>,
}

pub(super) fn plan_in(sheet: &Sheet, rule: &str, modifiers: &[&str]) -> Option<Plan> {
    if !sheet.rules.contains_key(canonical(rule)) {
        return None;
    }
    let layers = layers(sheet, rule, modifiers);
    let rules = cascaded(sheet, rule, modifiers);
    let pick = |field: fn(&Rule) -> Option<&str>| rules.iter().rev().find_map(|r| field(r));
    let own = scoped::merge(layers.iter().map(|layer| layer.base.vars));
    let _own = scoped::Own::enter(own);
    let mut base = Style::blank();
    for layer in &layers {
        apply(&mut base, &layer.base);
    }
    base.vars = own;
    inherit(&mut base);
    let derive = layers
        .iter()
        .rev()
        .find_map(|layer| layer.base.auto_states)
        .unwrap_or(false)
        && base.gradient.is_none()
        && layers.iter().any(|layer| layer.base.fill.is_some());
    let declared = |patch: fn(&Layer) -> &Patch| -> Vec<Patch> {
        layers
            .iter()
            .map(|layer| patch(layer))
            .filter(|patch| **patch != Patch::default())
            .cloned()
            .collect()
    };
    Some(Plan {
        own,
        base,
        derive,
        disabled: declared(|l| &l.disabled),
        duration: seconds(pick(|r| r.transition.as_deref())),
        easing: match pick(|r| r.easing.as_deref()) {
            Some("token") => crate::theme::motion::Ease::Token,
            Some("out") => crate::theme::motion::Ease::Out,
            _ => crate::theme::motion::Ease::Linear,
        },
        stages: [
            declared(|l| &l.selected),
            declared(|l| &l.hover),
            declared(|l| &l.focused),
            declared(|l| &l.pressed),
        ],
        variants: stateful(sheet, rule, modifiers)
            .into_iter()
            .cloned()
            .collect(),
        animation: rules.iter().rev().find_map(|r| r.animation.clone()),
    })
}

pub(super) fn resolve_plan(
    context: &crate::gfx::Context,
    sheet: &Sheet,
    plan: Option<&Plan>,
    id: Id,
    state: State,
) -> Style {
    let Some(plan) = plan else {
        return Style {
            fill: Color32::MAGENTA,
            text: Color32::MAGENTA,
            ..Style::blank()
        };
    };
    let _own = scoped::Own::enter(plan.own);
    if !state.enabled {
        let mut style = plan.base;
        for patch in &plan.disabled {
            apply(&mut style, patch);
        }
        if plan.derive && plan.disabled.is_empty() {
            style.fill = ink(tone::soft());
            style.text = ink(tone::dim());
            style.text_declared = true;
        }
        return style;
    }
    let (duration, easing) = (plan.duration, plan.easing);
    let mut result = plan.base;
    let stages = [
        ("select", state.selected),
        ("hover", state.hovered),
        ("focus", state.focused),
        ("press", state.pressed),
    ];
    for ((key, on), patches) in stages.into_iter().zip(&plan.stages) {
        let undeclared = patches.is_empty();
        let derived = plan.derive
            && !state.passive
            && undeclared
            && matches!(key, "hover" | "focus")
            && result.fill.a() > 0;
        if key != "select" && undeclared && !derived {
            continue;
        }
        let t = crate::theme::motion::ease(
            context,
            id.with(key),
            f32::from(u8::from(on)),
            duration,
            easing,
        );
        if t > 0.0 {
            let mut target = result;
            for patch in patches {
                apply(&mut target, patch);
            }
            if derived {
                target.fill = scoped::hover_fill(result.fill);
            }
            target.selected = if key == "select" {
                1.0
            } else {
                result.selected
            };
            result = mix(result, target, t);
        }
    }
    for (index, variant) in plan.variants.iter().enumerate() {
        let t = crate::theme::motion::ease(
            context,
            id.with(("ancestor", index)),
            f32::from(u8::from(ancestors_active(variant))),
            duration,
            easing,
        );
        if t > 0.0 {
            let mut target = result;
            apply(&mut target, &variant.layer.base);
            if state.hovered {
                apply(&mut target, &variant.layer.hover);
            }
            result = mix(result, target, t);
        }
    }
    match &plan.animation {
        Some(animation) => animate(context, sheet, id, animation, result),
        None => result,
    }
}

#[cfg(test)]
pub(super) fn resolve_in(
    context: &crate::gfx::Context,
    sheet: &Sheet,
    rule: &str,
    id: Id,
    state: State,
    modifiers: &[&str],
) -> Style {
    let plan = plan_in(sheet, rule, modifiers);
    resolve_plan(context, sheet, plan.as_ref(), id, state)
}

pub(super) fn animate(
    context: &crate::gfx::Context,
    sheet: &Sheet,
    id: Id,
    animation: &Animation,
    rest: Style,
) -> Style {
    let Some(frames) = sheet
        .keyframes
        .get(&animation.name)
        .filter(|f| !f.is_empty())
    else {
        return rest;
    };
    crate::theme::motion::moving();
    let now = context.input(|input| input.time());
    let laps = if animation.alternate { 2.0 } else { 1.0 };
    let mut rest = rest;
    rest.looping = animation.infinite;
    let cycle = if animation.infinite {
        ((now as f32 - animation.delay) / animation.duration.max(0.001)).rem_euclid(laps)
    } else {
        let frame = context.cumulative_frame_nr();
        let key = id.with("keyframes");
        let start = match context.data(|data| data.get_temp::<(f64, u64)>(key)) {
            Some((start, seen)) if seen + 1 >= frame => start,
            _ => now,
        };
        context.data_mut(|data| data.insert_temp(key, (start, frame)));
        let elapsed = (((now - start) as f32 - animation.delay) / animation.duration.max(0.001))
            .clamp(0.0, laps);
        if crate::theme::motion::reduced() {
            laps
        } else {
            if elapsed < laps {
                crate::util::capture::mark_dirty();
                context.request_repaint();
            }
            elapsed
        }
    };
    let mut phase = if animation.alternate && cycle > 1.0 {
        2.0 - cycle
    } else {
        cycle.min(1.0)
    };
    if animation.easing == Easing::Out {
        phase = 1.0 - (1.0 - phase) * (1.0 - phase);
    }
    let at = |patch: &Patch| {
        let mut style = rest;
        apply(&mut style, patch);
        style
    };
    let next = frames.iter().position(|(stop, _)| *stop >= phase);
    match next {
        None => at(&frames[frames.len() - 1].1),
        Some(0) => at(&frames[0].1),
        Some(index) => {
            let (from_stop, from) = &frames[index - 1];
            let (to_stop, to) = &frames[index];
            let span = (to_stop - from_stop).max(0.0001);
            mix(at(from), at(to), (phase - from_stop) / span)
        }
    }
}
