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
    let own = scoped::merge(layers.iter().map(|block| block.layer.base.vars));
    let _own = scoped::Own::enter(own);
    let mut style = Style::blank();
    for block in &layers {
        apply(&mut style, &block.layer.base);
    }
    style.vars = own;
    pace(&mut style, &layers);
    inherit(&mut style);
    style
}

fn pace(style: &mut Style, layers: &[&Block]) {
    let last = |field: fn(&Block) -> Option<&str>| {
        layers
            .iter()
            .rev()
            .find_map(|block| field(block))
            .map_or(0.0, |name| seconds(Some(name)))
    };
    style.transition = last(|block| block.transition.as_deref());
    style.arrival = last(|block| block.arrival.as_deref());
    style.reflow = last(|block| block.reflow.as_deref());
    style.easing = layers
        .iter()
        .rev()
        .find_map(|block| block.easing)
        .unwrap_or_default();
    style.exit = layers
        .iter()
        .rev()
        .find_map(|block| block.exit.as_ref())
        .map_or(0, exit_id);
}

thread_local! {
    static EXITS: std::cell::RefCell<Vec<Animation>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn exit_id(animation: &Animation) -> u32 {
    if animation.name == "none" {
        return 0;
    }
    EXITS.with(|exits| {
        let mut exits = exits.borrow_mut();
        let at = exits
            .iter()
            .position(|known| known == animation)
            .unwrap_or_else(|| {
                exits.push(animation.clone());
                exits.len() - 1
            });
        at as u32 + 1
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Leave {
    pub opacity: f32,
    pub scale: f32,
    pub translate: [f32; 4],
}

impl Animation {
    fn seconds(&self) -> f32 {
        match &self.pace {
            Some(pace) => seconds(Some(pace)),
            None => self.duration * motion_scale(),
        }
    }
}

pub(crate) fn leave(exit: u32, elapsed: f32) -> Option<Leave> {
    let animation = EXITS.with(|exits| exits.borrow().get((exit as usize).checked_sub(1)?).cloned())?;
    let pace = motion_scale();
    if crate::theme::motion::reduced() || pace <= 0.0 {
        return None;
    }
    let phase = (elapsed - animation.delay * pace) / animation.seconds().max(0.001);
    if phase >= 1.0 {
        return None;
    }
    let sheet = sheet();
    let frames = sheet.keyframes.get(&animation.name).filter(|frames| !frames.is_empty())?;
    let style = sample(frames, phase.max(0.0), animation.easing, Style::blank());
    Some(Leave {
        opacity: style.opacity,
        scale: style.scale,
        translate: style.translate,
    })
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

fn related<'a>(sheet: &'a Sheet, name: &str, modifiers: &[&str]) -> Vec<(&'a Rule, bool)> {
    let mut found: Vec<(&Rule, bool)> = Vec::new();
    for class in ["*", name].into_iter().chain(modifiers.iter().copied()) {
        let chain = chain(sheet, class);
        let last = chain.len();
        for (index, rule) in chain.into_iter().enumerate() {
            let own = index + 1 == last;
            match found
                .iter_mut()
                .find(|(known, _)| std::ptr::eq(*known, rule))
            {
                Some(known) => known.1 |= own,
                None => found.push((rule, own)),
            }
        }
    }
    found
}

fn matching<'a>(
    sheet: &'a Sheet,
    name: &str,
    modifiers: &[&str],
    stateful: bool,
) -> Vec<&'a Block> {
    let mut found: Vec<(&Block, bool)> = related(sheet, name, modifiers)
        .into_iter()
        .flat_map(|(rule, own)| rule.blocks.iter().map(move |block| (block, own)))
        .filter(|(block, _)| {
            block.query.as_ref().is_none_or(Query::matches)
                && block
                    .modifiers
                    .iter()
                    .all(|wanted| modifier_met(wanted, name, modifiers))
                && ancestors_match(block, stateful)
        })
        .collect();
    found.sort_by_key(|(block, own)| {
        let rank = block.rank;
        (rank.important, rank.origin, rank.weight, *own, rank.order)
    });
    found.into_iter().map(|(block, _)| block).collect()
}

pub(super) fn layers<'a>(sheet: &'a Sheet, name: &str, modifiers: &[&str]) -> Vec<&'a Block> {
    matching(sheet, name, modifiers, false)
}

pub(super) fn stateful<'a>(sheet: &'a Sheet, name: &str, modifiers: &[&str]) -> Vec<&'a Block> {
    matching(sheet, name, modifiers, true)
}

pub(crate) fn applied(name: &str, modifiers: &[&str], state: State) -> Vec<AppliedRule> {
    applied_in(&sheet(), name, modifiers, state)
}

pub(super) fn applied_in(
    sheet: &Sheet,
    name: &str,
    modifiers: &[&str],
    state: State,
) -> Vec<AppliedRule> {
    let mut blocks: Vec<&Block> = layers(sheet, name, modifiers)
        .into_iter()
        .chain(
            stateful(sheet, name, modifiers)
                .into_iter()
                .filter(|block| ancestors_active(block)),
        )
        .filter(|block| block.source.state.is_none_or(|wanted| state.is(wanted)))
        .collect();
    blocks.sort_by_key(|block| {
        let stage = block.source.state.map(|state| {
            ["selected", "hover", "focused", "pressed", "disabled"]
                .iter()
                .position(|known| *known == state)
        });
        (stage, block.stateful())
    });
    blocks
        .into_iter()
        .map(|block| AppliedRule {
            origin: block.rank.origin,
            line: block.source.line,
            selector: block.source.selector.clone(),
            declared: block.source.declared.clone(),
        })
        .collect()
}

pub(super) fn modifier_met(wanted: &str, name: &str, modifiers: &[&str]) -> bool {
    let present = |class: &str| {
        std::iter::once(&name)
            .chain(modifiers)
            .any(|known| *known == class || canonical(known) == class)
    };
    match wanted.strip_prefix('!') {
        Some(excluded) => !present(excluded),
        None => present(wanted),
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
    pub(super) stages: [Vec<Patch>; 4],
    pub(super) variants: Vec<Block>,
    pub(super) animation: Option<Animation>,
}

pub(super) fn plan_in(sheet: &Sheet, rule: &str, modifiers: &[&str]) -> Option<Plan> {
    if !sheet.rules.contains_key(canonical(rule)) {
        return None;
    }
    let layers = layers(sheet, rule, modifiers);
    let pick =
        |field: fn(&Block) -> Option<&str>| layers.iter().rev().find_map(|block| field(block));
    let own = scoped::merge(layers.iter().map(|block| block.layer.base.vars));
    let _own = scoped::Own::enter(own);
    let mut base = Style::blank();
    for block in &layers {
        apply(&mut base, &block.layer.base);
    }
    base.vars = own;
    pace(&mut base, &layers);
    inherit(&mut base);
    let derive = layers
        .iter()
        .rev()
        .find_map(|block| block.layer.base.auto_states)
        .unwrap_or(false)
        && base.gradient.is_none()
        && layers.iter().any(|block| block.layer.base.fill.is_some());
    let declared = |patch: fn(&Layer) -> &Patch| -> Vec<Patch> {
        layers
            .iter()
            .map(|block| patch(&block.layer))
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
        animation: layers
            .iter()
            .rev()
            .find_map(|block| block.animation.clone())
            .filter(|animation| animation.name != "none"),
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
    let (duration, easing) = (plan.duration, plan.base.easing);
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
        if on && let Some(ringless) = patches.iter().rev().find_map(|patch| patch.ringless) {
            result.ringless = ringless;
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
    let still = motion_scale() <= 0.0 || crate::theme::motion::reduced();
    let now = context.input(|input| input.time());
    let laps = if animation.alternate { 2.0 } else { 1.0 };
    let mut rest = rest;
    rest.looping = animation.infinite && !still;
    let cycle = if still {
        if animation.infinite { 0.0 } else { laps }
    } else if animation.infinite {
        crate::theme::motion::moving();
        ((now as f32 - animation.delay) / animation.duration.max(0.001)).rem_euclid(laps)
    } else {
        let pace = motion_scale();
        let duration = animation.seconds().max(0.001);
        let delay = animation.delay * pace;
        let start = started(context, id.with("keyframes"), animation, now, |resume| {
            f64::from(delay + duration * animation.easing.inverse(resume))
        });
        let elapsed = (((now - start) as f32 - delay) / duration).clamp(0.0, laps);
        if elapsed < laps {
            crate::theme::motion::moving();
            crate::util::capture::mark_dirty();
            context.request_repaint();
        }
        elapsed
    };
    let phase = if animation.alternate && cycle > 1.0 {
        2.0 - cycle
    } else {
        cycle.min(1.0)
    };
    sample(frames, phase, animation.easing, rest)
}

fn started(
    context: &crate::gfx::Context,
    key: Id,
    animation: &Animation,
    now: f64,
    skipped: impl FnOnce(f32) -> f64,
) -> f64 {
    let name = crate::util::fast::hash(&animation.name);
    let frame = context.cumulative_frame_nr();
    let mount = crate::theme::motion::mount();
    let known = context
        .data(|data| data.get_temp::<(f64, u64, u64)>(key))
        .filter(|(_, _, seen)| match mount {
            Some(mount) => !mount.fresh,
            None => seen + 1 >= frame,
        });
    let start = match known {
        Some((start, playing, _)) if playing == name => start,
        Some(_) => now,
        None => mount.map_or(now, |mount| {
            if mount.resume > 0.0 {
                mount.born - skipped(mount.resume)
            } else {
                mount.born
            }
        }),
    };
    context.data_mut(|data| data.insert_temp(key, (start, name, frame)));
    start
}

fn sample(
    frames: &[(f32, Patch)],
    phase: f32,
    easing: crate::theme::motion::Ease,
    rest: Style,
) -> Style {
    let at = |patch: &Patch| {
        let mut style = rest;
        apply(&mut style, patch);
        style
    };
    let first = &frames[0];
    let last = &frames[frames.len() - 1];
    let (from_stop, from, to_stop, to) = match frames.iter().position(|(stop, _)| *stop >= phase) {
        None if last.0 >= 1.0 => return at(&last.1),
        None => (last.0, at(&last.1), 1.0, rest),
        Some(0) if first.0 <= 0.0 || first.0 == phase => return at(&first.1),
        Some(0) => (0.0, rest, first.0, at(&first.1)),
        Some(index) => (
            frames[index - 1].0,
            at(&frames[index - 1].1),
            frames[index].0,
            at(&frames[index].1),
        ),
    };
    let share = (phase - from_stop) / (to_stop - from_stop).max(0.0001);
    mix(from, to, easing.at(share))
}
