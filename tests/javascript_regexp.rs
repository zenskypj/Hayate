use hayate::js::{Realm, Value};

fn check(source: &str) {
    assert_eq!(
        Realm::default().evaluate(source).unwrap(),
        Value::Boolean(true)
    );
}

#[test]
fn regexp_literal_and_cloned_matchers_have_independent_last_indices() {
    check(
        r#"
        function make() { return /a[b/]+/igy; }
        const a = make(), b = make();
        a.lastIndex = 1;
        const c = structuredClone(a);
        const d = new RegExp(a);
        const e = RegExp(a);
        const descriptor = Object.getOwnPropertyDescriptor(c, "lastIndex");
        const first = a.test("za/");
        const independent = [b, c, d].every(r =>
            r instanceof RegExp && r !== a && r.lastIndex === 0 &&
            r.source === "a[b/]+" && r.flags === "giy" && r.global && r.ignoreCase && r.sticky &&
            Object.getOwnPropertyNames(r).join() === "lastIndex");
        first && independent && a.lastIndex === 3 && e === a &&
            descriptor.writable && !descriptor.enumerable && !descriptor.configurable &&
            RegExp.prototype.source === "(?:)" && RegExp.prototype.global === undefined &&
            RegExp.prototype.flags === "" && new RegExp("a/b\n").source === "a\\/b\\n";
    "#,
    );
}

#[test]
fn regexp_accessors_observe_overrides_in_order_and_check_the_receiver() {
    check(
        r#"
        const re = /x/g;
        const flags = Object.getOwnPropertyDescriptor(RegExp.prototype, "flags");
        const order = [];
        const custom = new Proxy({}, {get(_, key) {order.push(key); return true}});
        const all = flags.get.call(custom);
        const original = re.flags;
        Object.defineProperty(re, "global", {value:false});
        Object.defineProperty(RegExp.prototype, "unicode", {get() {return true}});
        const changed = re.flags;
        let brand = false;
        try { Object.getOwnPropertyDescriptor(RegExp.prototype, "source").get.call({}); }
        catch (e) {brand = e instanceof TypeError;}
        all === "dgimsuvy" && order.join() === "hasIndices,global,ignoreCase,multiline,dotAll,unicode,unicodeSets,sticky" &&
            original === "g" && changed === "u" && brand &&
            flags.get.name === "get flags" && !flags.enumerable && flags.configurable &&
            RegExp.prototype.toString.call({source:42,flags:"xy"}) === "/42/xy" &&
            RegExp.length === 2 && RegExp.prototype[Symbol.search].length === 1;
    "#,
    );
}

#[test]
fn regexp_indices_are_utf16_ranges_and_named_entries_share_the_same_pairs() {
    check(
        r#"
        const prefix = "日".repeat(42) + "😀" + "あ".repeat(43);
        const s = prefix + "🍵xyz", offset = prefix.length;
        const match = /(?<tea>🍵)(x)(?<absent>a)?(?<suffix>y)/du.exec(s);
        const ranges = match.indices;
        const plain = /(.)/d.exec("😀");
        const split = s.split(/(🍵)/u);
        const replaced = s.replace(/(🍵)x/u,"$1!");
        match.index === offset && match.input === s && match.groups.tea === "🍵" &&
            ranges.length === 5 && ranges[0].join() === [offset,offset+4].join() &&
            ranges[1].join() === [offset,offset+2].join() && ranges[2][0] === offset+2 &&
            ranges[3] === undefined && Object.hasOwn(ranges.groups,"absent") &&
            ranges.groups.absent === undefined && ranges.groups.tea === ranges[1] &&
            ranges.groups.suffix === ranges[4] && Object.getPrototypeOf(ranges.groups) === null &&
            plain.indices[1].join() === "0,1" && plain.indices.groups === undefined &&
            !Object.hasOwn(/a/.exec("a"),"indices") && split[0] === prefix &&
            split[1] === "🍵" && split[2] === "xyz" && replaced === prefix + "🍵!yz";
    "#,
    );
}

#[test]
fn regexp_exec_coerces_last_index_and_uses_overrides_without_bypassing_readonly() {
    check(
        r#"
        let conversions = 0, failed = 0;
        const ordinary = /a/;
        ordinary.lastIndex = { valueOf(){conversions++;return 999} };
        const hit = ordinary.exec("abc");
        const frozen = Object.freeze(/x/g);
        for (const input of ["abc","x"]) {
            try { frozen.exec(input); } catch(e) { if (e instanceof TypeError) failed++; }
        }
        const custom = {exec(s){return s === "123" ? {} : null}};
        const invalid = /a/;
        invalid.exec = () => 3;
        try {invalid.test("a");} catch(e) { if(e instanceof TypeError) failed++; }
        const unicode = /./gu;
        unicode.lastIndex = 1;
        conversions === 1 && hit.index === 0 && failed === 3 &&
            RegExp.prototype.test.call(custom,123) && !RegExp.prototype.test.call(custom,0) &&
            unicode.exec("😀a")[0] === "😀" && unicode.lastIndex === 2;
    "#,
    );
}

#[test]
fn regexp_match_all_uses_species_and_observes_the_iterator_exec_method() {
    check(
        r#"
        const re = /foo/g;
        const log = [];
        function Matcher(source, flags) {
            log.push(source === re, flags);
            return {exec(s){
                log.push(this.lastIndex, s);
                if (this.lastIndex > 2) return null;
                this.lastIndex++;
                return ["bar"];
            }};
        }
        re.constructor = {[Symbol.species]:Matcher};
        re.lastIndex = 2;
        const iterator = "example".matchAll(re);
        const tag = Object.prototype.toString.call(iterator);
        const result = [...iterator];
        const like = {[Symbol.match]:true,source:"a",flags:"i"};
        tag === "[object RegExp String Iterator]" && result.length === 1 &&
            result[0][0] === "bar" && log.join() === "true,g,2,example,3,example" &&
            re.lastIndex === 2 && RegExp[Symbol.species] === RegExp &&
            new RegExp(like).test("A") && iterator.next().done;
    "#,
    );
}

#[test]
fn regexp_replacement_observes_custom_results_and_named_capture_getters() {
    check(
        r#"
        const log = [];
        const re = /ignored/g;
        let calls = 0;
        const groups = {get who() {log.push("name"); return "世界"}};
        re.exec = function(input) {
            log.push("exec");
            if (calls++) return null;
            return {0:"c", 1:12, 2:undefined, length:3, index:2, groups};
        };
        const text = "abcd".replace(re,"$<who>($&,$1,$2)");
        calls = 0;
        const functional = "abcd".replaceAll(re,(full, a, b, index, input, obj) =>
            [full, typeof a, b === undefined, index, input, obj === groups].join());
        text === "ab世界(c,12,)d" && functional === "abc,string,true,2,abcd,trued" &&
            log.join() === "exec,exec,name,exec,exec" &&
            "abaaba".replaceAll("aba","X") === "XX" &&
            "aaa".replaceAll("aa","x") === "xa" && "xy".replaceAll("","_") === "_x_y_";
    "#,
    );
}

#[test]
fn regexp_split_uses_sticky_species_and_preserves_capture_values() {
    check(
        r#"
        const re = /never/u;
        const marker = {};
        const called = [];
        function Splitter(pattern, flags) {
            called.push(pattern === re, flags);
            return {exec(s) {
                called.push(this.lastIndex);
                if (s[this.lastIndex] !== ",") return null;
                this.lastIndex++;
                return [",", marker, undefined];
            }};
        }
        re.constructor = {[Symbol.species]:Splitter};
        const result = "😀,a,".split(re,4);
        const receiver = {constructor:{[Symbol.species]:Splitter}, flags:"\ud800"};
        RegExp.prototype[Symbol.split].call(receiver, "a", 0);
        result.length === 4 && result[0] === "😀" && result[1] === marker &&
            result[2] === undefined && result[3] === "a" && re.lastIndex === 0 &&
            called.join() === "true,uy,0,2,3,4,false,\ud800y";
    "#,
    );
}

#[test]
fn regexp_legacy_accessors_reuse_the_successful_input_and_respect_the_realm() {
    check(
        r#"
        const hit = /(?<word>cat)(s)?/;
        hit.test("🐾cats!");
        const first = [RegExp.$1, RegExp.$2, RegExp.$9, RegExp.lastMatch, RegExp["$+"],
                       RegExp.leftContext, RegExp["$'"], RegExp.input].join("|");
        hit.test("no");
        RegExp.$_ = 42;
        const unchanged = RegExp.input === "42" && RegExp["$&"] === "cats" && RegExp["$`"] === "🐾";
        "A1B2".replace(/([0-9])/g, "x");
        const replace = RegExp.$1 === "2" && RegExp.$_ === "A1B2";
        "aa/bb".split(/(\/)/);
        const split = RegExp.$1 === "/" && RegExp.rightContext === "bb";
        let threw = false;
        try {Reflect.get(RegExp, "$1", {});} catch(e) {threw = e instanceof TypeError;}
        first === "cat|s||cats|s|🐾|!|🐾cats!" && unchanged && replace && split && threw;
    "#,
    );
}

#[test]
fn regexp_compile_keeps_prior_literal_instances_and_structured_clones_independent() {
    check(
        r#"
        function same() {return /a/g;}
        const one = same(), two = same(), copy = structuredClone(one);
        one.lastIndex = 10;
        const self = one.compile(/b/i);
        const frozen = Object.freeze(same());
        let rejected = 0;
        try {frozen.compile("z");} catch(e) {if (e instanceof TypeError) rejected++;}
        try {one.compile(two, "");} catch(e) {if (e instanceof TypeError) rejected++;}
        class Sub extends RegExp {}
        try {new Sub().compile("z");} catch(e) {if (e instanceof TypeError) rejected++;}
        const input = {toString(){two.compile("c"); return "c";}};
        self === one && one.lastIndex === 0 && one.test("B") && two.source === "a" &&
            two.exec(input)[0] === "c" && copy.source === "a" && same().source === "a" &&
            frozen.source === "z" && rejected === 3;
    "#,
    );
}

#[test]
fn regexp_unicode_sets_validate_reserved_punctuators_and_character_ranges() {
    check(
        r#"
        const invalid = ["[!~!!]", "[(]", "[-a]", "[a-]", "[&&]", "[a&&]", "[a&&b--c]", "[\\d-x]", "[a-b-c]"];
        let count = 0;
        for (const source of invalid) {
            try {new RegExp(source,"v");} catch(e) {if(e instanceof SyntaxError) count++;}
        }
        count === invalid.length && /[\-\/\!\!]/v.test("!") &&
            /[a-z]/v.test("x") && /[^^]/v.test("a") && /[\x61-\u007a]/u.test("q") &&
            /\uD83D\uDE00/u.test("😀") && !/\uDE00/u.test("😀") &&
            /\uDE00/u.test("\uDE00") && /\uDE00/.test("😀") &&
            /\cB/.test("\x02") && /[\c0]/.test("\x10") && /\u12\x/.test("u12x");
    "#,
    );
}

#[test]
fn regexp_named_groups_decode_identifiers_and_keep_branch_order() {
    check(
        r#"
        const re = /(?<\u{3c0}>a)|(?<z>b)|(?<π>c)/du;
        const hit = re.exec("c");
        const replacement = "cab".replace(/(?<π>a)|(?<π>c)/g,"[$<π>]");
        const callback = "ab".replace(/(?<x>a)|(?<x>b)/g, (_,a,b,i,s,g)=>g.x);
        let invalid = 0;
        for (const source of ["(?<a>x)(?<a>y)", "(?<🐈>x)", "(?<1x>x)", "(?<x>a)\\k<y>"]) {
            try {new RegExp(source);} catch(e) {if(e instanceof SyntaxError) invalid++;}
        }
        invalid === 4 && Object.keys(hit.groups).join() === "π,z" &&
            hit.groups.π === "c" && hit.groups.z === undefined &&
            hit.indices.groups.π === hit.indices[3] && replacement === "[c][a]b" && callback === "ab" &&
            /\k<word>(?<word>a)\k<word>/.test("aa") && /^(a|(b))\2c$/.test("ac") &&
            /^(?:(?<x>a)|(?<x>b))\k<x>$/.test("bb") && !/^(?:(?<x>a)|(?<x>b))\k<x>$/.test("ab");
    "#,
    );
}

#[test]
fn required_backreferences_keep_fixed_width_in_lookbehind() {
    check(
        r#"
        /(.)(?<=\1\1)/.exec("abb")[1] === "b" &&
        /(?=(?<first>ab))(?<=\k<first>)/.exec("abab").index === 2 &&
        /^(?:x(y)|z)\1$/.test("z") && /^(?!(a))\1b$/.test("b") &&
        /^(?:x(y))?\1$/.test("") && !/^(a)\1$/.test("a")
    "#,
    );
}

#[test]
fn intrinsic_global_matching_and_replacement_share_correct_utf16_ranges() {
    check(
        r#"
        const re = /(?<x>あ|🙌)(\d*)/gu;
        const input = 'abc'.repeat(48) + '🙌12あ3🙌';
        const all = input.match(re);
        if (all.join() !== '🙌12,あ3,🙌' || re.lastIndex || RegExp.$1 !== '🙌') throw "match";
        const result = input.replace(re, '$2<$<x>>');
        if (!result.endsWith('12<🙌>3<あ><🙌>') || RegExp.$1 !== '🙌' || RegExp.$2 !== '') throw "replace";
        let called = 0;
        input.replace(re, (value, x, n, index) => {
            if (called === 0 && (RegExp.lastMatch !== '🙌' || index !== 144 || re.lastIndex !== 0)) throw 'state';
            if (called === 1 && index !== 148) throw "utf16";
            ++called;
            return x;
        });
        const overridden = /a/g;
        overridden.exec = () => null;
        called === 3 && 'a'.match(overridden) === null &&
        '🙌'.match(/(?:)/gu).length === 2 && '🙌'.match(/(?:)/g).length === 3 &&
        '🙌'.replace(/(?:)/gu, '-') === '-🙌-' && 'a b'.match(/\w/gy).join() === 'a'
    "#,
    );
}
