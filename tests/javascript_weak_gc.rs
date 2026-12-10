//! Weak references, ephemerons and finalization must agree on reachability.
//! https://tc39.es/ecma262/2026/multipage/managing-memory.html
//! https://tc39.es/ecma262/2026/multipage/managing-memory.html#sec-weak-ref-objects
use hayate::js::{ErrorKind, Limits, Realm, Value};

fn yes(realm: &mut Realm, source: &str) {
    assert_eq!(
        realm.evaluate(source).unwrap(),
        Value::Boolean(true),
        "{source}"
    );
}

#[test]
fn weak_map_does_not_keep_a_dead_key_value_cycle_alive() {
    let mut realm = Realm::default();
    realm
        .evaluate("var cache = new WeakMap(); var key = {}; cache.set(key, {back: key});")
        .unwrap();
    realm.collect_garbage();
    let live = realm.live_objects();
    realm.evaluate("key = null;").unwrap();
    realm.collect_garbage();
    assert!(
        realm.live_objects() + 2 <= live,
        "weak key/value cycle leaked"
    );
}

#[test]
fn weak_set_releases_members_but_strong_map_and_set_keep_them() {
    let mut realm = Realm::default();
    realm.evaluate("var weak = new WeakSet(); var a = {}; weak.add(a); var strong = new Map(); var b = {}; strong.set(b, {v: 7}); var set = new Set([b]);").unwrap();
    realm.collect_garbage();
    let live = realm.live_objects();
    realm.evaluate("a = null; b = null;").unwrap();
    realm.collect_garbage();
    assert_eq!(realm.live_objects(), live - 1);
    yes(&mut realm, "strong.get(set.values().next().value).v === 7");
}

#[test]
fn weak_map_ephemeron_chains_reach_a_fixed_point_without_recursion() {
    let mut realm = Realm::default();
    realm.evaluate("var map = new WeakMap(); var anchor = {}; var key = anchor; for (var i = 0; i < 1000; i++) { var next = {n: i}; map.set(key, next); key = next; } key = null; next = null;").unwrap();
    realm.collect_garbage();
    yes(
        &mut realm,
        "var cursor = anchor; for (var j = 0; j < 1000; j++) cursor = map.get(cursor); cursor.n === 999",
    );
    let live = realm.live_objects();
    realm.evaluate("cursor = null; anchor = null;").unwrap();
    realm.collect_garbage();
    assert!(
        realm.live_objects() + 1001 <= live,
        "unrooted ephemeron chain leaked"
    );
}

#[test]
fn mutually_dependent_weak_maps_do_not_make_their_keys_live() {
    let mut realm = Realm::default();
    realm.evaluate("var left = new WeakMap(); var right = new WeakMap(); var a = {}; var b = {}; left.set(a, b); right.set(b, a);").unwrap();
    realm.collect_garbage();
    let live = realm.live_objects();
    realm.evaluate("a = null; b = null;").unwrap();
    realm.collect_garbage();
    assert_eq!(realm.live_objects(), live - 2);
}

#[test]
fn ephemeron_values_can_activate_symbol_keys_in_other_weak_maps() {
    let mut realm = Realm::default();
    realm.evaluate("var first = new WeakMap(), second = new WeakMap(); var anchor = {}; var symbol = Symbol(); var value = {v: 42}; first.set(anchor, symbol); second.set(symbol, value); symbol = null; value = null;").unwrap();
    realm.collect_garbage();
    yes(&mut realm, "second.get(first.get(anchor)).v === 42");
    let live = realm.live_objects();
    realm.evaluate("anchor = null;").unwrap();
    realm.collect_garbage();
    assert!(
        realm.live_objects() + 2 <= live,
        "symbol ephemeron value leaked"
    );
}

#[test]
fn weak_map_insert_helpers_follow_ephemeron_lifetimes() {
    let mut realm = Realm::default();
    realm
        .evaluate(
            r#"
            var cache = new WeakMap();
            var anchor = {};
            var key = Symbol();
            cache.getOrInsert(anchor, key);
            cache.getOrInsertComputed(key, () => ({ answer: 42 }));
            key = null;
            "#,
        )
        .unwrap();
    realm.collect_garbage();
    yes(&mut realm, "cache.get(cache.get(anchor)).answer === 42");
    let live = realm.live_objects();
    realm.evaluate("anchor = null;").unwrap();
    realm.collect_garbage();
    assert!(realm.live_objects() + 2 <= live);
}

#[test]
fn weak_symbol_keys_are_live_through_property_keys_and_descriptors() {
    for descriptor in [false, true] {
        let mut realm = Realm::default();
        realm.evaluate(&format!("var map = new WeakMap(); var key = Symbol('key'); map.set(key, {{v: 42}}); var owner = {{}}; if ({descriptor}) Object.defineProperty(owner, key, {{get() {{ return 1; }}}}); else owner[key] = 1; key = null;")).unwrap();
        realm.collect_garbage();
        yes(
            &mut realm,
            "map.get(Object.getOwnPropertySymbols(owner)[0]).v === 42",
        );
        let live = realm.live_objects();
        realm.evaluate("owner = null;").unwrap();
        realm.collect_garbage();
        assert!(
            realm.live_objects() + 2 <= live,
            "symbol key kept its value alive"
        );
    }
}

#[test]
fn well_known_symbols_keep_values_alive_after_visible_properties_are_replaced() {
    let mut realm = Realm::default();
    realm.evaluate("var map = new WeakMap(); map.set(Symbol.isConcatSpreadable, {v: 8}); var ref = new WeakRef(Symbol.isConcatSpreadable); Symbol = null;").unwrap();
    realm.collect_garbage();
    // The symbol remains an intrinsic even after its visible constructor is
    // replaced. Recovering it through WeakRef must find the same WeakMap key.
    yes(
        &mut realm,
        "ref.deref() !== undefined && map.get(ref.deref()).v === 8",
    );
}

#[test]
fn swept_weak_keys_cannot_alias_reused_object_slots() {
    let mut realm = Realm::default();
    realm.evaluate("var map = new WeakMap(); var set = new WeakSet(); var key = {}; map.set(key, 7); set.add(key); key = null;").unwrap();
    realm.collect_garbage();
    yes(
        &mut realm,
        "var clean = true; for (let i = 0; i < 100; i++) { let fresh = {}; if (map.has(fresh) || set.has(fresh)) clean = false; } clean",
    );
}

#[test]
fn collection_entry_budget_survives_gc_and_weak_deletion() {
    let mut realm = Realm::default();
    realm.evaluate("var map = new WeakMap(); var keys = []; for (let i = 0; i < 100; i++) { let key = Symbol(); keys.push(key); map.set(key, i); }").unwrap();
    realm.collect_garbage();
    yes(
        &mut realm,
        "var removed = 0; for (let key of keys) if (map.delete(key)) removed++; removed === 100",
    );
}

#[test]
fn weak_ref_brand_is_internal_and_targets_are_not_own_properties() {
    let mut realm = Realm::default();
    yes(
        &mut realm,
        r#"
        var target = {}, ref = new WeakRef(target), rejected = 0;
        for (let receiver of [{}, WeakRef.prototype, {'\u0000weak-target': target}, new Proxy(ref, {})]) {
            try { WeakRef.prototype.deref.call(receiver); } catch (e) { if (e instanceof TypeError) rejected++; }
        }
        Reflect.ownKeys(ref).length === 0 && ref.deref() === target && rejected === 4 &&
        Object.prototype.toString.call(ref) === '[object WeakRef]'
    "#,
    );
}

#[test]
fn weak_ref_targets_are_cleared_before_arena_reuse() {
    let mut realm = Realm::default();
    realm
        .evaluate("var key = {v: 42}; var ref = new WeakRef(key);")
        .unwrap();
    realm.collect_garbage();
    yes(&mut realm, "ref.deref() === key");
    realm.evaluate("key = null;").unwrap();
    realm.collect_garbage();
    yes(
        &mut realm,
        "var replacements = []; for (let i = 0; i < 100; i++) replacements.push({i}); ref.deref() === undefined",
    );
}

#[test]
fn weak_ref_supports_nonregistered_symbols_and_rejects_registered_symbols() {
    let mut realm = Realm::default();
    yes(
        &mut realm,
        "var key = Symbol('weak'); var ref = new WeakRef(key); var rejected = false; try { new WeakRef(Symbol.for('strong')); } catch (e) { rejected = e instanceof TypeError; } rejected && ref.deref() === key && new WeakRef(Symbol.iterator).deref() === Symbol.iterator",
    );
    realm.evaluate("key = null;").unwrap();
    realm.collect_garbage();
    yes(&mut realm, "ref.deref() === undefined");
}

#[test]
fn weak_constructors_require_new_and_validate_before_observing_new_target() {
    let mut realm = Realm::default();
    yes(
        &mut realm,
        r#"
        var rejected = 0, reads = 0;
        for (let make of [() => WeakRef({}), () => FinalizationRegistry(() => {})]) {
            try { make(); } catch (e) { if (e instanceof TypeError) rejected++; }
        }
        var target = new Proxy(function(){}, {get(t, k) { if (k === 'prototype') reads++; return t[k]; }});
        try { Reflect.construct(WeakRef, [1], target); } catch (e) { if (e instanceof TypeError) rejected++; }
        try { Reflect.construct(FinalizationRegistry, [1], target); } catch (e) { if (e instanceof TypeError) rejected++; }
        rejected === 4 && reads === 0
    "#,
    );
}

#[test]
fn weak_constructors_use_new_target_and_intrinsic_fallback_prototypes() {
    let mut realm = Realm::default();
    yes(
        &mut realm,
        r#"
        function Other() {} Other.prototype = 1;
        var target = {}, ref = Reflect.construct(WeakRef, [target], Other);
        var registry = Reflect.construct(FinalizationRegistry, [() => {}], Other);
        class Derived extends WeakRef {}
        var derived = new Derived(target);
        Object.getPrototypeOf(ref) === WeakRef.prototype && ref.deref() === target &&
        Object.getPrototypeOf(registry) === FinalizationRegistry.prototype &&
        derived instanceof Derived && derived.deref() === target
    "#,
    );
}

#[test]
fn finalization_registry_validates_brands_targets_tokens_and_held_values() {
    let mut realm = Realm::default();
    yes(
        &mut realm,
        r#"
        var registry = new FinalizationRegistry(() => {}), target = {}, errors = 0;
        var cases = [
            () => new FinalizationRegistry({}),
            () => registry.register(1, 2),
            () => registry.register(target, target),
            () => registry.register(target, 1, 2),
            () => registry.unregister(1),
            () => FinalizationRegistry.prototype.register.call({}, target, 1),
            () => FinalizationRegistry.prototype.unregister.call(new WeakRef(target), target)
        ];
        for (let make of cases) try { make(); } catch (e) { if (e instanceof TypeError) errors++; }
        errors === cases.length && registry.register(target, 1) === undefined &&
        registry.unregister({}) === false && FinalizationRegistry.prototype.unregister.length === 1 &&
        Object.prototype.toString.call(registry) === '[object FinalizationRegistry]'
    "#,
    );
}

#[test]
fn finalization_unregister_removes_all_cells_for_object_or_symbol_token() {
    let mut realm = Realm::default();
    yes(
        &mut realm,
        r#"
        var registry = new FinalizationRegistry(() => {}), token = {}, symbol = Symbol();
        registry.register({}, 1, token); registry.register({}, 2, token); registry.register({}, 3, symbol);
        registry.unregister(token) === true && registry.unregister(token) === false &&
        registry.unregister(symbol) === true && registry.unregister(symbol) === false
    "#,
    );
}

#[test]
fn finalization_cleanup_runs_after_collection_at_a_later_checkpoint() {
    let mut realm = Realm::default();
    realm.evaluate("var events = []; var target = {}; var registry = new FinalizationRegistry(value => events.push(value)); registry.register(target, 'held');").unwrap();
    realm.collect_garbage();
    yes(&mut realm, "events.length === 0");
    realm.evaluate("target = null;").unwrap();
    realm.collect_garbage();
    // Collection itself must not call JavaScript. The next script executes
    // first, and the cleanup job runs at that script's checkpoint.
    yes(&mut realm, "events.length === 0");
    yes(&mut realm, "events.length === 1 && events[0] === 'held'");
    realm.collect_garbage();
    yes(&mut realm, "events.length === 1");
}

#[test]
fn unregister_can_cancel_already_queued_finalization_cells() {
    let mut realm = Realm::default();
    realm.evaluate("var events = []; var token = {}; var target = {}; var registry = new FinalizationRegistry(value => events.push(value)); registry.register(target, 7, token); target = null;").unwrap();
    realm.collect_garbage();
    yes(&mut realm, "registry.unregister(token)");
    yes(&mut realm, "events.length === 0");
}

#[test]
fn finalization_held_values_are_strong_but_targets_and_tokens_are_weak() {
    let mut realm = Realm::default();
    realm.evaluate("var events = []; var registry = new FinalizationRegistry(held => events.push(held.v)); var target = {}; var token = {}; var held = {v: 9}; var targetRef = new WeakRef(target); var tokenRef = new WeakRef(token); var heldRef = new WeakRef(held); registry.register(target, held, token); target = null; token = null; held = null;").unwrap();
    realm.collect_garbage();
    yes(
        &mut realm,
        "targetRef.deref() === undefined && tokenRef.deref() === undefined && heldRef.deref().v === 9",
    );
    yes(&mut realm, "events.length === 1 && events[0] === 9");
    realm.collect_garbage();
    yes(&mut realm, "heldRef.deref() === undefined");
}

#[test]
fn unreachable_registries_do_not_keep_held_values_alive_or_run_callbacks() {
    let mut realm = Realm::default();
    realm.evaluate("var calls = 0; var target = {}; var held = {}; var heldRef = new WeakRef(held); var registry = new FinalizationRegistry(() => calls++); registry.register(target, held); registry = null; target = null; held = null;").unwrap();
    realm.collect_garbage();
    yes(&mut realm, "heldRef.deref() === undefined && calls === 0");
}

#[test]
fn throwing_finalizers_resume_remaining_cells_without_repeating_delivery() {
    let mut realm = Realm::default();
    realm.evaluate("var events = []; var a = {}, b = {}, c = {}; var registry = new FinalizationRegistry(value => { events.push(value); throw new Error('cleanup failed'); }); registry.register(a, 1); registry.register(b, 2); registry.register(c, 3); a = null; b = null; c = null;").unwrap();
    realm.collect_garbage();
    assert!(realm.evaluate("0").is_err());
    // The host drains requeued cleanup jobs at the same checkpoint. Verify
    // every cleared cell was removed before its throwing callback ran.
    yes(
        &mut realm,
        "events.length === 3 && events.toSorted().join(',') === '1,2,3'",
    );
    realm.collect_garbage();
    yes(&mut realm, "events.length === 3");
}

#[test]
fn finalization_cells_are_charged_against_the_live_allocation_limit() {
    let mut realm = Realm::new(Limits {
        allocations: 1000,
        ..Limits::default()
    });
    // A while loop without a block avoids charging per-iteration lexical
    // scopes; the retained finalization cells must exhaust the budget.
    let error = realm.evaluate("var target = {}; var registry = new FinalizationRegistry(() => {}); var i = 0; while (i < 2000) registry.register(target, i++);").unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit);
    assert!(error.message.contains("allocation"), "{error:?}");
}

#[test]
fn symbol_keys_in_class_field_initializers_keep_ephemeron_values_alive() {
    let mut realm = Realm::default();
    realm.evaluate("var map = new WeakMap(); var key = Symbol(); map.set(key, {v: 42}); var Holder = class { [key] = 1; }; key = null;").unwrap();
    realm.collect_garbage();
    yes(
        &mut realm,
        "map.get(Object.getOwnPropertySymbols(new Holder())[0]).v === 42",
    );
}

#[test]
fn symbol_keys_in_suspended_assignment_references_survive_collection() {
    let mut realm = Realm::default();
    realm.evaluate("var map = new WeakMap(); var key = Symbol(); map.set(key, {v: 42}); var holder = {}; function* task() { holder[key] = yield 1; } var iterator = task(); iterator.next(); key = null;").unwrap();
    realm.collect_garbage();
    yes(
        &mut realm,
        "iterator.next(8); holder[Object.getOwnPropertySymbols(holder)[0]] === 8 && map.get(Object.getOwnPropertySymbols(holder)[0]).v === 42",
    );
}

#[test]
fn suspended_super_assignments_retain_the_original_base_object() {
    let mut realm = Realm::default();
    // A class method supplies the supported super context. Detaching its
    // home object's prototype leaves only the suspended assignment reference
    // strongly retaining base. Check that exact GC root before resuming.
    realm.evaluate("var base = { set x(value) { this.result = value + 1; } }; var baseRef = new WeakRef(base); var Holder = class { *task() { super.x = yield 1; } }; Object.setPrototypeOf(Holder.prototype, base); var owner = new Holder(); var iterator = owner.task(); iterator.next(); Object.setPrototypeOf(Holder.prototype, null); base = null;").unwrap();
    realm.collect_garbage();
    yes(&mut realm, "baseRef.deref() !== undefined");
    yes(
        &mut realm,
        "Object.setPrototypeOf(Holder.prototype, baseRef.deref()); iterator.next(41); owner.result === 42",
    );
}

#[test]
fn class_constructors_and_private_instances_are_not_permanent_gc_roots() {
    let mut realm = Realm::default();
    realm.evaluate("var Constructor = class { #value = {}; }; var instance = new Constructor(); var constructorRef = new WeakRef(Constructor); var instanceRef = new WeakRef(instance); Constructor = null; instance = null;").unwrap();
    realm.collect_garbage();
    yes(
        &mut realm,
        "constructorRef.deref() === undefined && instanceRef.deref() === undefined",
    );
}

#[test]
fn weak_deletion_after_reclaiming_builtins_does_not_underflow_the_budget() {
    let mut realm = Realm::default();
    realm
        .evaluate("var key = {}, map = new WeakMap([[key, 1]]); Math = null;")
        .unwrap();
    realm.collect_garbage();
    yes(&mut realm, "map.delete(key) && !map.has(key)");
}

#[test]
fn finalization_after_reclaiming_builtins_does_not_underflow_the_budget() {
    for unregister in [false, true] {
        let mut realm = Realm::default();
        realm.evaluate("var calls = 0, target = {}, token = {}; var registry = new FinalizationRegistry(() => calls++); registry.register(target, 1, token); Math = null;").unwrap();
        realm.collect_garbage();
        if unregister {
            yes(&mut realm, "registry.unregister(token) && calls === 0");
        } else {
            realm.evaluate("target = null;").unwrap();
            realm.collect_garbage();
            realm.evaluate("0").unwrap();
            yes(&mut realm, "calls === 1");
        }
    }
}

#[test]
fn finalization_accepts_unregistered_symbol_targets_and_rejects_registered_ones() {
    let mut realm = Realm::default();
    yes(
        &mut realm,
        "var events = [], symbol = Symbol(), token = Symbol(), errors = 0; var registry = new FinalizationRegistry(value => events.push(value)); registry.register(symbol, 7, token); try { registry.register(Symbol.for('key'), 1); } catch (e) { if (e instanceof TypeError) errors++; } try { registry.register({}, 1, Symbol.for('token')); } catch (e) { if (e instanceof TypeError) errors++; } errors === 2",
    );
    realm.evaluate("symbol = null;").unwrap();
    realm.collect_garbage();
    realm.evaluate("0").unwrap();
    yes(&mut realm, "events.length === 1 && events[0] === 7");
}
