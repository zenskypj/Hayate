use hayate::js::{Limits, ScriptPage};

fn check(html: &str) {
    let page = ScriptPage::parse(html, Limits::default());
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn nested_rules_keep_source_order_parent_specificity_and_group_conditions() {
    check(
        r#"<!doctype html>
    <style>
        .card, #sibling {
            --braces: { one: 2; two: 3 };
            width: 5px;
            & { min-width: 7px; }
            @media (min-width: 1px) {
                @supports (display: flex) {
                    width: 12px;
                    > .title, strong { color: red; }
                    .outer & > .title { height: 22px; }
                }
            }
            @media (max-width: 0px) { width: 13px; }
            .body { &.expanded { width: 99px } }
            @layer nested { & > .title { opacity: 0.25 } }
            :is(&, .fallback) > .title { padding-left: 9px; }
            color: green;
        }
        .outer .card .title { color: blue }
        .order { color: blue; & { color: green } color: red }
    </style>
    <div class=outer><section class=card>
        <div class=title></div><div class="body expanded"></div>
        <span><strong>bold</strong></span>
    </section></div><strong id=other></strong><aside class=order></aside>
    <script>
        function style(s) { return getComputedStyle(document.querySelector(s)); }
        const title = style('.title');
        if (title.color !== 'rgb(255, 0, 0)' || title.height !== '22px') throw 'parent specificity and relative selectors: ' + title.color + '/' + title.height;
        if (title.opacity !== '0.25' || title.paddingLeft !== '9px') throw 'nested layer and :is(): ' + title.opacity + '/' + title.paddingLeft;
        if (style('.card').width !== '12px' || style('.body').width !== '99px') throw 'conditional and deep nesting: ' + style('.card').width + '/' + style('.body').width;
        if (style('.card strong').color !== 'rgb(255, 0, 0)' || style('#other').color === 'rgb(255, 0, 0)') throw 'descendant';
        if (style('.order').color !== 'rgb(255, 0, 0)') throw 'incorrect declaration order';
    </script>"#,
    );
}

#[test]
fn scope_is_bound_to_the_query_root_including_within_logical_selectors() {
    check(
        r#"<!doctype html><section><div id=root><span id=direct></span><i><span></span></i></div></section>
    <script>
        const el = document.getElementById('root');
        if (document.querySelector(':scope') !== document.documentElement) throw 'document';
        if (el.querySelectorAll(':scope > span').length !== 1) throw 'child combinator';
        if (el.querySelector(':is(:scope) > span').id !== 'direct') throw 'is()';
        if (el.querySelector(':scope') !== null || !el.matches(':scope')) throw 'receiver';
        if (el.closest(':scope') !== el || el.closest('section:scope') !== null) throw 'closest';
        if (!CSS.supports('selector(&)')) throw 'selector()';
    </script>"#,
    );
}

#[test]
fn text_spacing_is_inherited_and_changes_real_intrinsic_widths() {
    check(
        r#"<!doctype html>
    <style>
        div { display:inline flow-root; font: 20px monospace; white-space: pre }
        .spaced { word-spacing: 5px; letter-spacing: .1em; font: 20px monospace; text-transform:uppercase }
    </style>
    <div id=normal>A B</div><div id=more class=spaced><span>A B</span></div><div id=again>A B</div>
    <script>
        const s = getComputedStyle(document.querySelector('span'));
        if (s.letterSpacing !== "2px" || s.wordSpacing !== "5px" || s.textTransform !== 'uppercase') throw 'inheritance ' + s.letterSpacing + s.wordSpacing;
        const width = id => document.getElementById(id).getBoundingClientRect().width;
        if (Math.abs(width('more') - width('normal') - 11) > .1 || width('again') !== width('normal')) throw 'spacing ' + [width('normal'),width('more'),width('again')];
        if (getComputedStyle(document.getElementById('more')).display !== 'inline-block') throw 'display';
        if (!CSS.supports('display', 'inline flex') || CSS.supports('display', 'flex grid')) throw 'display parsing';
    </script>"#,
    );
}

#[test]
fn indent_tabs_and_wrapping_use_computed_values() {
    check(
        r#"<!doctype html>
    <style>
        body { margin:0 }
        div { width:200px; margin:0; padding:0; font: 16px monospace; white-space:preserve nowrap; tab-size:40px }
        i { display:inline-block; width:5px; height: 5px }
        #para { text-indent:10% each-line }
        #pre { white-space-collapse:break-spaces; text-wrap:wrap }
    </style>
    <div id=para><i id=a></i><br><i id=b></i></div>
    <div id=tabs>A&#9;<i id=c></i></div>
    <div id=pre></div>
    <script>
        const el = id => document.getElementById(id);
        const x = id => el(id).getBoundingClientRect().left;
        if (x("a") !== 20 || x("b") !== 20 || x("c") !== 40) throw 'offset ' + [x("a"),x("b"),x("c")];
        if (getComputedStyle(el('tabs')).tabSize !== '40px' || getComputedStyle(el('tabs')).whiteSpace !== 'pre') throw 'pre';
        const pre = getComputedStyle(el('pre'));
        if (pre.whiteSpace !== 'break-spaces' || pre.textWrapMode !== 'wrap' || pre.whiteSpaceCollapse !== 'break-spaces') throw 'wrap ' + pre.whiteSpace;
        if (CSS.supports('tab-size','-1') || CSS.supports('text-indent','2px 5px')) throw 'errors';
    </script>"#,
    );
}

#[test]
fn transform_longhands_are_composed_for_client_bounds_and_hits() {
    check(
        r#"<!doctype html><style>
        body { margin: 0 }
        div { transform-origin: 0 0 }
        #box { width: 40px; height: 20px; translate: 50% 10px; scale: 200% 3; transform: translate3d(5px,0,0) }
        #inner { width: 10px; height: 5px; transform: matrix(1,0,0,1,2,3) }
        #spin { width: 20px; height: 10px; translate: 80px; rotate: z 90deg }
    </style>
    <div id=box><div id=inner></div></div><div id=spin></div>
    <script>
        const e = id => document.getElementById(id);
        function checkRect(id, x, y, w, h) {
            const r = e(id).getBoundingClientRect();
            if (Math.abs(r.x-x) + Math.abs(r.y-y) + Math.abs(r.width-w) + Math.abs(r.height-h) > 0.01)
                throw id + [r.x, r.y, r.width, r.height];
        }
        checkRect('box', 30, 10, 80, 60);
        checkRect('inner',34,19,20,15);
        checkRect('spin',70,20,10,20);
        const s = getComputedStyle(e('box'));
        if (e('box').offsetWidth !== 40 || s.width !== '40px' || s.scale !== '2 3' || s.translate !== '50% 10px') throw 'layout dimensions';
        if (s.transform !== 'matrix(1, 0, 0, 1, 5, 0)') throw s.transform;
        if (document.elementFromPoint(39,21) !== e('inner')) throw 'transformed hit';
        e('box').style.transform = 'skewX(45deg) scaleY(2)';
        checkRect('box',20,10,160,120);
        if (CSS.supports('transform','scale(1,,2)')) throw 'bad transform';
    </script>"#,
    )
}

#[test]
fn hit_stacks_exclude_clipped_and_noninteractive_layers() {
    check(
        r#"<!doctype html>
    <style>
       body { margin:0 }
       div { position:absolute; width:100px; height:100px; left:0; top:0 }
       #clip { overflow:hidden; height:10px }
       #fake { pointer-events:none; z-index:10 }
       #top { z-index:5; translate:10px 15px }
    </style>
    <div id=base></div><div id=clip><div id=inside></div></div><div id=top></div><div id=fake></div>
    <script>
        const els = document.elementsFromPoint(20,30);
        const ids = els.map(e => e.id).filter(Boolean).join();
        if (ids !== 'top,base' || els[els.length - 1] !== document.documentElement) throw 'stack ' + ids;
        if (document.elementsFromPoint(-1,0).length || document.elementsFromPoint(NaN,0).length) throw 'outside';
        if (document.elementFromPoint(20,30) !== els[0] || document.elementsFromPoint.length !== 2) throw 'first match';
        let threw = false;
        try { document.elementsFromPoint(0); } catch (e) { threw = e instanceof TypeError; }
        if (!threw) throw 'argument required';
    </script>"#,
    )
}

#[test]
fn scroll_into_view_applies_margins_padding_options_and_clamping() {
    check(
        r#"<!doctype html>
    <div style="overflow:auto; height:100px; width:200px; scroll-padding-top:10px" id=scroller>
      <div style="height:180px"></div><div id=target style="height:20px; scroll-margin-block-start:6px"></div>
      <div style="height:160px"></div>
    </div>
    <script>
        const scroller = document.querySelector('#scroller'), target = document.querySelector('#target');
        target.scrollIntoView({container:'nearest'});
        if (scroller.scrollTop !== 164) throw 'start ' + scroller.scrollTop;
        if (getComputedStyle(target).scrollMarginTop !== '6px') throw 'logical margin';
        target.scrollIntoView({block:'nearest'});
        if (scroller.scrollTop !== 164) throw 'nearest';
        target.scrollIntoView(false);
        if (scroller.scrollTop !== 100) throw 'end ' + scroller.scrollTop;
        target.scrollIntoView({block:'center',behavior:'instant'});
        if (scroller.scrollTop !== 132) throw 'center ' + scroller.scrollTop;
        let threw=false; try { target.scrollIntoView({inline:'sideways'}); } catch (e) { threw = e instanceof TypeError; }
        if (!threw) throw 'bad option';
    </script>"#,
    )
}

#[test]
fn visibility_distinguishes_boxes_from_opacity_and_hidden_content() {
    check(
        r#"<!doctype html>
    <div style="opacity:0"><div id=transparent>visible</div></div>
    <div id=hidden style="visibility:hidden">hidden</div>
    <div id=none style="display:none">no box</div>
    <div id=content style="content-visibility:hidden; height:20px"><div id=child>skipped</div></div>
    <script>
        const el = id => document.getElementById(id);
        if (!el('transparent').checkVisibility() || el('transparent').checkVisibility({opacityProperty:true})) throw 'opacity';
        if (!el('hidden').checkVisibility() || el('hidden').checkVisibility({checkVisibilityCSS:true})) throw 'visibility';
        if (el('none').checkVisibility() || el('none').getClientRects().length || document.createElement('i').checkVisibility()) throw 'no box';
        if (!el('content').checkVisibility() || el('child').checkVisibility() || el('child').offsetHeight !== 0) throw 'skipped';
    </script>"#,
    )
}

#[test]
fn cssom_rejects_invalid_mutations_and_keeps_custom_property_case_and_priority() {
    check(
        r##"<!doctype html>
    <div style="--X: one !important; --x: two; --X: three; color: red; bogus: 1"></div>
    <script>
    const el = document.querySelector('div'), s = el.style;
    function eq(a,b){if(a!==b)throw String(a)+' !== '+String(b)}
    eq(s.length,3);
    eq(s.getPropertyValue('--X'),'one');
    eq(s.getPropertyPriority('--x'),'');
    eq(s.getPropertyPriority('--X'),'important');
    eq(s.removeProperty('--x'),'two');
    eq(s.getPropertyValue('--X'),'one');
    eq(s.getPropertyValue('bogus'),'');
    eq('marginLeft' in s,true);
    eq('margin-left' in s,true);
    eq('background' in s,true);
    eq('notACSSProperty' in s,false);
    eq('then' in s,false);
    eq(s.then,undefined);
    eq(getComputedStyle(el).madeUp,undefined);
    eq(s.parentRule,null);
    s.madeUp = 47;
    eq(s.madeUp,47);
    eq(s.getPropertyValue('made-up'),'');
    s.setProperty('bogus','green');
    s.setProperty('COLOR','blue','unknown');
    s.color = 'not-a-color';
    s.color = 'pink !important';
    s.color = 'green; bogus: purple';
    eq(s.color,'red');
    eq(s.length,2);
    s.setProperty('COLOR','#00f','IMPORTANT');
    eq(s.color,'rgb(0, 0, 255)');
    eq(s.getPropertyPriority('CoLoR'),'important');
    eq(getComputedStyle(el).color,s.color);
    eq(s[2],undefined);
    eq(s.item(2),'');
    eq(0 in s,true);
    eq(2 in s,false);
    s.setProperty('COLOR',null,'anything');
    eq(s.color,'');
    s.removeProperty('--X');
    eq(el.getAttribute('style'),'');
    let caught = 0;
    for (const m of ['setProperty','getPropertyValue','getPropertyPriority','removeProperty','item']) {
        try { s[m]() } catch (e) { if (e instanceof TypeError) caught++ }
    }
    eq(caught,5);
    </script>"##,
    );
}

#[test]
fn cssom_expands_and_reconstitutes_sides_without_overriding_other_priorities() {
    check(
        r#"<!doctype html><div></div><script>
    let s = document.querySelector('div').style;
    function eq(a,b){if(a!==b)throw String(a)+' !== '+String(b)}
    s.cssText = 'margin: 1px 2px; margin-top: invalid; padding-left: 5px !important; padding:0';
    eq(s.length,8);
    eq(s.marginRight,'2px');
    eq(s.marginTop,'1px');
    eq(s.margin,'1px 2px');
    eq(s.paddingLeft,'5px');
    eq(s.padding,'');
    s.setProperty('margin-right','4px');
    eq(s.margin,'1px 4px 1px 2px');
    eq(s.removeProperty('margin'),'1px 4px 1px 2px');
    eq(s.length,4);
    s.padding = null;
    eq(s.length,0);
    s.setProperty('padding','0 5px','important');
    eq(s.getPropertyPriority('padding-right'),'important');
    eq(s.cssText,'padding: 0px 5px !important;');
    eq(s.paddingBottom,'0px');
    s.gap = '4px 6px';
    eq(s.rowGap,'4px');
    eq(s.columnGap,'6px');
    eq(s.gridRowGap,'4px');
    s.gap='-1px';
    eq(s.gap,'4px 6px');
    </script>"#,
    );
}

#[test]
fn html_attributes_only_reflect_on_their_own_interfaces() {
    check(
        r#"<!doctype html><div></div><a></a><form></form><label></label><script>
      const box = document.querySelector('div');
      for (const name of ['target','alt','placeholder','action','method','enctype','for','htmlFor']) {
        box[name] = box;
        if (box[name] !== box || box.hasAttribute(name)) throw name;
      }
      for (const tag of ['a','form']) {
        const el = document.querySelector(tag);
        el.target = 'frame';
        if (el.target !== 'frame' || el.getAttribute('target') !== 'frame') throw tag;
      }
      const label = document.querySelector('label');
      label.htmlFor = 'x';
      if (label.getAttribute('for') !== 'x') throw 'label';
    </script>"#,
    );
}

#[test]
fn background_lists_and_edge_offsets_compute_independently() {
    check(
        r#"<!doctype html><div></div><script>
      const el = document.querySelector('div'), s = el.style;
      const v = getComputedStyle(el);
      function eq(a,b){if(a!==b)throw String(a)+' !== '+String(b)}
      s.background = 'url("spot") right 10px bottom 20px / cover no-repeat content-box padding-box, red center / 75% repeat-x fixed';
      eq(v.backgroundColor,'rgb(255, 0, 0)');
      eq(v.backgroundPosition,'calc(100% - 10px) calc(100% - 20px), 50% 50%');
      eq(v.backgroundRepeat,'no-repeat, repeat-x');
      eq(v.backgroundSize,'cover, 75%');
      eq(v.backgroundAttachment,'scroll, fixed');
      eq(v.backgroundClip,'padding-box, border-box');
      eq(v.backgroundOrigin,'content-box, padding-box');
      s.backgroundRepeat = 'repeat no-repeat';
      eq(v.backgroundRepeat,'repeat-x');
      s.backgroundSize = 'auto, 20px 30px, contain';
      eq(v.backgroundSize,'auto, 20px 30px, contain');
      s.backgroundSize = '1px,';
      eq(v.backgroundSize,'auto, 20px 30px, contain');
      for (let val of ['red, url(x)', 'none / cover', 'red blue', 'top top', 'left / -2px', 'repeat-x repeat-y', 'bogus red']) {
        if (CSS.supports('background',val)) throw val;
      }
      s.background = 'blue';
      eq(v.backgroundSize,'auto');
      eq(v.backgroundOrigin,'padding-box');
    </script>"#,
    );
}

#[test]
fn box_alignment_distinguishes_axes_and_normalizes_shorthand_and_overflow() {
    check(
        r#"<!doctype html><div style="width:80px;display:flex;justify-content:safe center"><b style="flex:none;width:100px"></b></div>
    <script>
    const d = document.querySelector("div"), s=d.style, c=getComputedStyle(d);
    function eq(a,b){if(a!==b)throw String(a)+' !== '+String(b)}
    eq(document.querySelector("b").getBoundingClientRect().left,d.getBoundingClientRect().left);
    eq(c.justifyContent, "safe center");
    s.justifyItems="right legacy";
    eq(s.justifyItems,"legacy right");
    eq(c.justifyItems,"legacy right");
    s.placeItems = "safe self-end unsafe center";
    eq(c.alignItems,"safe self-end");
    eq(c.justifyItems,"unsafe center");
    s.placeItems = "first baseline";
    eq(s.placeItems,"baseline");
    eq(c.placeItems,"baseline");
    s.placeContent = "last baseline";
    eq(s.placeContent,"last baseline start");
    eq(c.justifyContent,"start");
    s.placeSelf = "unsafe normal unsafe normal";
    eq(c.placeSelf,"unsafe normal");
    for (const [p, v] of [['align-content','safe normal'],['align-self','left'],['align-self','space-between'],['justify-content','last baseline'],['justify-items','auto'],['place-content','left normal']]) {
        if(CSS.supports(p,v))throw p+' '+v;
    }
    </script>"#,
    );
}

#[test]
fn geometry_interfaces_match_layout_and_preserve_two_and_three_dimensional_coordinates() {
    check(
        r#"<!doctype html><div style="width:30px;height:20px"></div><script>
      function eq(a,b){if(a!==b)throw String(a)+' !== '+String(b)}
      const rect = document.querySelector('div').getBoundingClientRect();
      eq(rect instanceof DOMRect,true); eq(rect.toJSON().width,30);
      rect.x=20; rect.width=-12;
      eq(rect.right,20); eq(rect.left,8);
      const quad = DOMQuad.fromRect(rect);
      eq(quad.getBounds().width,12);
      const t = new DOMMatrix().translateSelf(10,-5).scaleSelf(2,3);
      eq(t.is2D,true); eq(t.e,10); eq(t.d,3);
      eq(t.transformPoint({x:2,y:2}).x,14);
      eq(t.inverse().transformPoint({x:14,y:1}).x,2);
      const m = new DOMMatrixReadOnly('translate(5px, 6px) scale(2)');
      eq(m.toString(),'matrix(2, 0, 0, 2, 5, 6)');
      const v = DOMMatrix.fromMatrix({m44:2}).translate(3,4,5);
      eq(v.is2D,false); eq(v.transformPoint().z,5);
      eq(DOMMatrix.fromFloat64Array(v.toFloat64Array()).m44,2);
      const a = new DOMMatrix([0,0,0,0,0,0]).invertSelf();
      eq(a.is2D,false); eq(Number.isNaN(a.m44),true);
      let thrown = false;
      try { DOMMatrix.fromMatrix({a:2,m11:3}) } catch (e) { thrown=e instanceof TypeError }
      eq(thrown,true);
    </script>"#,
    );
}

#[test]
fn typed_numbers_check_dimensions_and_preserve_unresolved_expressions() {
    check(
        r#"<!doctype html><script>
        function eq(a,b){if(a!==b)throw String(a)+' !== '+String(b)}
        eq(CSS.in(1).to('px').value,96);
        eq(CSS.turn(1).to('deg').value,360);
        eq(CSS.ms(1000).to('s').value,1);
        eq(CSS.px(2).mul(3).value,6);
        eq(new CSSMathSum(CSS.cm(1),CSS.mm(10)).toSum('mm','cm').values[0].value,20);
        eq(CSSNumericValue.parse('calc(1px + 1in)').to('px').value,97);
        const t=CSS.em(3).sub(CSS.px(1));
        eq(t instanceof CSSMathSum,true); eq(t.values.length,2);
        eq(CSS.percent(15).add(CSS.px(2)).type().percentHint,'length');
        eq(String(new CSSMathClamp(CSS.px(1), CSS.percent(20),CSS.px(8))),'clamp(1px, 20%, 8px)');
        let count = 0;
        for (const fn of [()=>CSS.px(1).add(CSS.s(1)), ()=>CSS.em(1).to('px'), ()=>CSS.px(Infinity)]) {
          try {fn()} catch(e) {if(e instanceof TypeError)count++}
        }
        eq(count,3);
        eq(String(new CSSKeywordValue('auto')),'auto');
        const x = new CSSUnparsedValue(['one','two',new CSSVariableReferenceValue('--p')]);
        eq(x.length,3); eq(String(x),'one/**/two/**/var(--p)');
        x[0] = 'hi'; eq(x[0],'hi'); eq([...x][0],'hi');
        eq(CSS.escape('1 a'), '\\31 \\ a');
    </script>"#,
    );
}

#[test]
fn typed_style_maps_are_live_distinguish_used_values_and_validate_atomic_updates() {
    check(
        r#"<!doctype html><div style="width:50%;color:blue"></div><script>
        const el = document.querySelector('div');
        const style = el.attributeStyleMap, computed = el.computedStyleMap();
        function eq(a,b){if(a!==b)throw String(a)+' !== '+String(b)}
        eq(style instanceof StylePropertyMap,true);
        eq(style,el.attributeStyleMap);
        eq(computed instanceof StylePropertyMapReadOnly,true);
        eq(style.get('HEIGHT'),undefined);
        eq(String(computed.get('width')),'50%');
        style.set('width',CSS.cm(2.54));
        eq(style.get('WiDtH').unit,'cm');
        eq(Math.round(computed.get('width').value),96);
        eq(style.size,2);
        style.set('transition-duration',CSS.s(1),CSS.ms(500));
        style.append('transition-duration', '0.25s');
        eq(style.getAll('transition-duration').length,3);
        let count=0;
        for (const v of [CSS.s(1),CSS.number(0),'auto 10px']) {
            try { style.set('width',v) } catch(e) { if (e instanceof TypeError) count++ }
        }
        eq(count,3);
        eq(style.get('width').value,2.54);
        el.style.display = 'grid';
        eq(style.get('display').value,'grid');
        style.set('--v',new CSSUnparsedValue(['5px']));
        style.set('height',new CSSUnparsedValue([new CSSVariableReferenceValue('--v')]));
        eq(computed.get('height').value,5);
        eq(style.get('height')[0].variable,'--v');
        style.delete('display');
        eq(style.has('display'),false);
        eq(String(CSSStyleValue.parse('width','20px')),'20px');
        style.clear();
        eq(el.style.length,0);
    </script>"#,
    );
}

#[test]
fn typed_transforms_compose_and_keep_relative_units_until_matrix_conversion() {
    check(
        r#"<!doctype html><div></div><script>
        const value = new CSSTransformValue([new CSSTranslate(CSS.px(5),CSS.px(8)),new CSSScale(2,3)]);
        const el = document.querySelector('div');
        function eq(a,b){if(a!==b)throw String(a)+' !== '+String(b)}
        eq(value.is2D,true);
        eq(value.toMatrix().transformPoint({x:2,y:2}).x,9);
        el.attributeStyleMap.set('transform',value);
        eq(el.attributeStyleMap.get('transform')[0].y.value,8);
        eq(el.computedStyleMap().get('transform').length,2);
        value[0] = new CSSTranslate(CSS.percent(20),CSS.em(1));
        let caught = false;
        try {value.toMatrix()} catch(e){caught=e instanceof TypeError}
        eq(caught,true);
        const m = new CSSMatrixComponent(new DOMMatrix().translate(3,4,5));
        eq(m.is2D,false);
        m.is2D = true;
        eq(m.toMatrix().m43,0);
    </script>"#,
    );
}

#[test]
fn typography_shorthands_support_invalid_value_rejection_and_inheritance() {
    check(
        r#"<body><article style="direction:rtl;text-align:start;font-variant-caps:small-caps;font-kerning:none"><div id="d"></div></article>
    <script>
    const d = document.getElementById('d'), s=d.style, c=getComputedStyle(d);
    function eq(a,b) { if (a!==b) throw Error(a+' expected '+b); }
    s.fontVariantNumeric='slashed-zero oldstyle-nums';
    s.fontVariantNumeric='lining-nums oldstyle-nums';
    eq(s.fontVariantNumeric,'oldstyle-nums slashed-zero');
    eq(c.fontVariantCaps,'small-caps'); eq(c.fontKerning,'none');
    s.fontFeatureSettings='"dlig" on, "liga" off';
    eq(c.fontFeatureSettings,'"dlig", "liga" 0');
    s.fontSynthesis='small-caps style';
    eq(c.fontSynthesis,'style small-caps'); eq(c.fontSynthesisWeight,'none');
    s.textWrap='balance wrap'; eq(c.textWrap,'balance');
    s.textWrapMode='nowrap'; eq(c.textWrap,'nowrap balance');
    s.textAlign='match-parent'; eq(c.textAlign,'right');
    s.cssFloat='inline-start'; eq(c.cssFloat,'right');
    s.maxHeight='min-content'; eq(s.maxHeight,'min-content');
    s.perspective='2em'; eq(c.perspective,'32px');
    s.margin='calc(2em + 3ex)'; eq(c.marginLeft,'56px');
    s.perspective='20%'; eq(s.perspective,'2em');
    s.font='14px serif'; eq(c.fontVariantCaps,'normal');
    </script>"#,
    );
}

#[test]
fn nested_css_rules_are_live_across_edits_and_detach_cleanly() {
    check(
        r#"<style id="s">.outer {color: red; .inner { margin: 1px } --a: ok; }</style>
    <div class="outer"><div class="inner" id="p">Test</div></div>
    <script>
    const sheet = document.getElementById('s').sheet, top = sheet.cssRules[0], inner=top.cssRules[0];
    const p = document.getElementById('p'), c=getComputedStyle(p);
    function eq(a,b){if (a!==b) throw Error(String(a)+' expected '+String(b));}
    eq(top instanceof CSSGroupingRule,true);eq(inner instanceof CSSStyleRule,true);
    eq(top.cssRules[1] instanceof CSSNestedDeclarations,true);
    eq(top.cssRules[1].cssText,'--a: ok;');
    eq(inner.style.parentRule,inner); eq(inner.parentRule,top);
    eq(inner.parentStyleSheet,sheet); eq(inner.style instanceof CSSStyleDeclaration,true);
    eq(inner.selectorText,'& .inner');
    inner.style.margin='3px'; eq(c.marginTop,'3px');
    inner.styleMap.set('margin-left',CSS.px(5));eq(c.marginLeft,'5px');
    top.insertRule('& div {padding:2px}');
    eq(c.paddingLeft,'2px');eq(top.cssRules.item(1),inner);
    sheet.insertRule('body {}');eq(sheet.cssRules[1],top);
    inner.selectorText='& .other';eq(c.marginTop,'0px');
    inner.selectorText='%';eq(inner.selectorText,'& .other');
    inner.selectorText='& div';eq(c.marginTop,'3px');
    top.deleteRule(1);eq(c.marginTop,'0px');eq(inner.parentRule,null);eq(inner.parentStyleSheet,null);
    inner.style='margin:4px';eq(inner.style.marginLeft,'4px');eq(c.marginLeft,'0px');
    sheet.deleteRule(1);eq(top.parentStyleSheet,null);eq(top.cssRules[0].parentRule,top);
    </script>"#,
    );
}

#[test]
fn registered_properties_compute_before_inheritance_and_var_substitution() {
    check(
        r#"
    <style id="s">
        @property --gap { syntax:"<length>"; inherits:true; initial-value:4px }
        @property --local { syntax:"<color>"; inherits:false; initial-value:red }
        @property --bad { syntax:"<length>"; inherits:true; initial-value:2em }
        .parent { font-size:12px; --gap:2em; --local:green }
        #child {font-size:20px; --fallback:var(--gap); margin-left:var(--fallback); color:var(--local) }
    </style>
    <div class="parent"><div id="child"></div></div>
    <script>
    const c = document.getElementById('child'), computed = getComputedStyle(c);
    const rules = document.getElementById('s').sheet.cssRules;
    function eq(a,b) { if(a!==b) throw Error(String(a)+' expected '+String(b)); }
    eq(rules.length,4);eq(rules[0] instanceof CSSPropertyRule,true);
    eq(rules[0].syntax,'<length>');eq(rules[0].initialValue,'4px');eq(rules[0].inherits,true);
    eq(computed.getPropertyValue('--gap'),'24px');eq(computed.marginLeft,'24px');
    eq(computed.color,'rgb(255, 0, 0)');
    c.style.setProperty('--gap','nonsense');eq(computed.marginLeft,'24px');
    c.style.setProperty('--gap','calc(1em + 2px)');eq(computed.marginLeft,'22px');
    c.style.setProperty('--gap','initial');eq(computed.marginLeft,'4px');
    CSS.registerProperty({name:'--gap',syntax:'<length> | thin',inherits:false,initialValue:'6px'});
    eq(computed.marginLeft,'6px');
    CSS.registerProperty({name:'--n',syntax:'<integer>#',initialValue:'1, 2'});
    c.style.setProperty('--n','calc(7 / 2), 2');eq(computed.getPropertyValue('--n'),'4, 2');
    let duplicate, invalid;
    try { CSS.registerProperty({name:'--gap'}) } catch(e) { duplicate=e.name; }
    try { CSS.registerProperty({name:'--r',syntax:'<angle>',initialValue:'2em'}) } catch(e) { invalid=e.name; }
    eq(duplicate,'InvalidModificationError');eq(invalid,'SyntaxError');
    </script>"#,
    );
}

#[test]
fn keyword_order_and_font_settings_distinguish_specified_and_computed_values() {
    check(
        r#"<!doctype html><div></div><script>
        const el = document.querySelector('div'), style = el.style;
        style.setProperty('hanging-punctuation', 'last allow-end first');
        style.setProperty('hanging-punctuation', 'force-end allow-end');
        style.setProperty('word-space-transform', 'auto-phrase space');
        style.setProperty('word-space-transform', 'auto-phrase');
        if (style.getPropertyValue('hanging-punctuation') !== 'last allow-end first' ||
            style.getPropertyValue('word-space-transform') !== 'auto-phrase space') throw style.cssText;
        style.setProperty('margin-trim', 'block-end block-start');
        style.fontFeatureSettings = '"tnum", "hist", "tnum" off';
        const computed = getComputedStyle(el);
        if (computed.getPropertyValue('margin-trim') !== 'block' ||
            computed.fontFeatureSettings !== '"hist", "tnum" 0') throw computed.fontFeatureSettings;
        if (CSS.supports('font-variant-alternates', 'historical-forms(foo)')) throw 'invalid function';
    </script>"#,
    );
}

#[test]
fn size_shorthands_expand_atomically_and_fit_content_keeps_its_limit() {
    check(
        r#"<!doctype html><style>div { size: 70px 30px; min-size: 10px; }</style><div></div><script>
        const el = document.querySelector('div');
        if (el.offsetWidth !== 70 || el.offsetHeight !== 30) throw 'size cascade';
        el.style.setProperty('max-size', 'fit-content(20px) 100px');
        el.style.setProperty('max-size', '10px -1px');
        if (el.style.maxWidth !== 'fit-content(20px)' || el.style.maxHeight !== '100px') throw el.style.cssText;
        el.style.minWidth = 'calc(1px - 2px)';
        if (getComputedStyle(el).minWidth !== '0px') throw 'min-width';
    </script>"#,
    );
}

#[test]
fn relative_colors_resolve_channels_and_keep_explicit_opaque_alpha() {
    check(
        r#"<!doctype html><div style="color:rgba(40, 20, 10, .5)"></div><script>
        const el = document.querySelector('div');
        function color(input, expected) {
            el.style.backgroundColor = input;
            const actual = getComputedStyle(el).backgroundColor;
            if (actual !== expected) throw input + ' -> ' + actual;
        }
        color('rgb(from currentcolor b g calc(r + 5) / 1)', 'color(srgb 0.0392156863 0.0784313725 0.1764705882)');
        if (el.style.backgroundColor !== 'rgb(from currentcolor b g calc(5 + r) / 1)') throw 'lost alpha';
        color('color(from currentcolor srgb r g b)', 'color(srgb 0.1568627451 0.0784313725 0.0392156863 / 0.5)');
        color('alpha(from blue / calc(alpha * 0.5))', 'color(srgb 0 0 1 / 0.5)');
        color('contrast-color(black)', 'rgb(255, 255, 255)');
        if (CSS.supports('color','rgb(from red h g b)') || CSS.supports('color','alpha(from blue / r)')) throw 'bad channel';
    </script>"#,
    );
}

#[test]
fn registered_colors_resolve_in_the_declaring_elements_scheme() {
    check(
        r#"<!doctype html><style>
        @property --ink {syntax:"<color>";inherits:true;initial-value:black}
        @property --paper {syntax:"<color>";inherits:true;initial-value:white}
        div {color-scheme:dark;--ink:light-dark(red,green);--paper:Canvas;--alias:var(--ink);color:var(--alias)}
        span {color-scheme:light;background-color:var(--paper)}
        </style><div><span></span></div><script>
        const el = document.querySelector('div');
        if (getComputedStyle(el).color !== 'rgb(0, 128, 0)') throw getComputedStyle(el).color;
        const bg = getComputedStyle(document.querySelector('span')).backgroundColor;
        if (bg !== 'rgb(18, 18, 18)') throw bg;
        el.style.cssText = 'width: 100px; height: 200px;';
        if (el.style.cssText !== 'width: 100px; height: 200px;') throw el.style.cssText;
    </script>"#,
    );
}

#[test]
fn style_maps_validate_combinations_and_preserve_inheritance() {
    check(
        r#"<!doctype html><div><span></span></div><script>
        const el=document.querySelector('div'), map=el.attributeStyleMap;
        const child=document.querySelector('span');
        map.set('scroll-behavior',new CSSKeywordValue('smooth'));
        map.set('fill-rule',new CSSKeywordValue('evenodd'));
        map.set('touch-action','pan-down pan-x pinch-zoom');
        map.set('overscroll-behavior','contain none');
        map.set('scroll-snap-type','inline mandatory');
        map.set('scrollbar-gutter','both-edges stable');
        const cs=getComputedStyle(el);
        if (cs.touchAction!=='pan-x pan-down pinch-zoom' || cs.scrollbarGutter!=='stable both-edges') throw el.style.cssText;
        if (cs.overscrollBehaviorY!=='none' || cs.overscrollBehaviorX!=='contain') throw 'axis';
        if (child.computedStyleMap().get('fill-rule').value!=='evenodd' ||
            child.computedStyleMap().get('scroll-behavior').value!=='auto') throw 'inherit';
        if (CSS.supports('contain','size inline-size') || CSS.supports('touch-action','pan-right pan-x') ||
            CSS.supports('scroll-snap-type','none mandatory') || CSS.supports('paint-order','stroke stroke')) throw 'bad grammar';
        if (String(map.get('scroll-snap-type'))!=='inline mandatory') throw 'snap';
    </script>"#,
    );
}

#[test]
fn sparse_colors_distinguish_resolved_and_typed_currentcolor() {
    check(
        r#"<!doctype html><div style="color:red"><span></span></div><script>
        const el=document.querySelector('div'), map=el.attributeStyleMap;
        map.set('outline-color', new CSSKeywordValue('currentcolor'));
        map.set('caret-color', 'transparent');
        if (getComputedStyle(el).outlineColor!=='rgb(255, 0, 0)') throw 'resolved';
        if (el.computedStyleMap().get('outline-color').value!=='currentcolor') throw 'typed';
        if (map.get('caret-color').constructor!==CSSStyleValue) throw 'opaque';
        if (getComputedStyle(document.querySelector('span')).caretColor!=='rgba(0, 0, 0, 0)') throw 'inherit';
        map.set('background-blend-mode','multiply, screen');
        if (map.getAll('background-blend-mode').length!==2) throw 'layers';
    </script>"#,
    );
}

#[test]
fn fixed_table_uses_first_row_and_column_hints_before_later_content() {
    check(
        r#"<!doctype html><style>
        table {table-layout:fixed; width:300px; border-spacing:0} td {padding:0; border:0}
        </style><table><col style="width:50px"><col><col>
        <tr><td style="width:120px">a</td><td style="width:70px">b</td><td>c</td></tr>
        <tr><td>averyveryveryverylongword</td><td>d</td><td>e</td></tr></table>
        <script>
        const cells=document.querySelectorAll('td');
        const widths=Array.from(cells).map(el=>el.offsetWidth);
        if (widths.join()!=='50,70,180,50,70,180') throw widths.join();
    </script>"#,
    );
}

#[test]
fn typed_percentages_keep_their_dimension_when_clamped_or_cancelled() {
    check(
        r#"<!doctype html><div></div><script>
        const el = document.querySelector('div');
        const map = el.attributeStyleMap, computed = el.computedStyleMap();
        for (const name of ['width','min-height','max-width','padding-top']) {
            map.set(name, CSS.percent(-10));
            if (String(computed.get(name)) !== '0%') throw name + ': ' + computed.get(name);
        }
        map.set('left', 'calc(20% - 20%)');
        map.set('margin-bottom', CSS.percent(-5));
        if (computed.get('left').unit !== 'percent' || computed.get('margin-bottom').value !== -5) throw 'offset';
        if (CSS.supports('border-top-width','0%')) throw 'border';
        const t = new CSSMathSum(CSS.px(1), CSS.percent(3)).type();
        if (t.percentHint !== 'length' || t.length !== 1 || t.percent !== undefined) throw 'hint';
        el.style.margin = '5px';
        if (map.get('margin').constructor !== CSSStyleValue) throw 'shorthand';
        let threw = false;
        try { map.set('margin', CSS.px(2)); } catch (e) { threw = e instanceof TypeError; }
        if (!threw || el.style.margin !== '5px') throw 'typed shorthand';
    </script>"#,
    );
}

#[test]
fn selectors_distinguish_empty_and_wildcard_namespaces_and_non_element_subjects() {
    check(
        r#"<!doctype html><style>[*|key] { opacity: .5 }</style>
        <section></section><script>
        const root = document.querySelector("section");
        const plain = document.createElementNS(null, "item");
        const custom = document.createElementNS("urn:test", "item");
        custom.setAttributeNS("urn:test", "p:key", "ok");
        root.append(plain, custom);
        if (root.querySelectorAll("*|item").length !== 2 || root.querySelector("|item") !== plain ||
            root.querySelectorAll("|*").length !== 1 || root.querySelector(":not(*|*)")) throw "element namespace";
        if (root.cloneNode(true).querySelectorAll("|item").length !== 1 ||
            custom.cloneNode().namespaceURI !== "urn:test") throw "cloned namespace";
        if (root.querySelector("[*|key=ok]") !== custom || root.querySelector("[|key], [key]") ||
            getComputedStyle(custom).opacity !== "0.5") throw "attribute namespace";
        if (root.querySelector("::first-line, :first-letter, ::slotted(item)")) throw "pseudo-element";
        for (const invalid of ["unknown|item", "*|.foo", "::slotted(div > b)", "::slotted()"]) {
            let caught = false;
            try { root.querySelector(invalid) } catch (e) { caught = e.name === "SyntaxError" }
            if (!caught) throw "accepted " + invalid;
        }
        </script>"#,
    );
}

#[test]
fn target_selector_tracks_fragment_navigation_and_the_first_matching_element() {
    check(
        r#"<!doctype html><style>:target { opacity: .5 }</style>
        <b id="日本"></b><b id="日本"></b><a name="old"></a>
        <script>
        location.hash = "日本";
        const first = document.querySelector("b");
        if (document.querySelectorAll(":target").length !== 1 || !first.matches(":target") ||
            first.cloneNode(true).matches(":target") || getComputedStyle(first).opacity !== "0.5") throw "fragment";
        location.hash = "old";
        if (!document.querySelector("a:target") || first.matches(":target") ||
            getComputedStyle(first).opacity !== "1") throw "named anchor";
        location.hash = "";
        if (document.querySelector(":target")) throw "empty fragment";
        </script>"#,
    );
}

#[test]
fn cssom_preserves_wide_gamut_and_missing_channels_in_inherited_and_mixed_colors() {
    check(
        r#"<!doctype html><div><span></span></div><script>
        const parent = document.querySelector("div"), child = parent.firstElementChild;
        const style = getComputedStyle(child);
        function eq(actual, expected) { if (actual !== expected) throw actual + " != " + expected; }
        parent.style.color = "color(display-p3 120% -.3 50% / 60%)";
        eq(parent.style.color, "color(display-p3 1.2 -0.3 0.5 / 0.6)");
        eq(style.color, parent.style.color);
        child.style.background = "color(from currentcolor display-p3 b g r)";
        eq(style.backgroundColor, "color(display-p3 0.5 -0.3 1.2 / 0.6)");
        child.style.color = "oklab(50% none 0.2 / none)";
        eq(style.color, "oklab(0.5 none 0.2 / none)");
        child.style.color = "color-mix(in srgb, rgb(none 0 0 / none), red 40%)";
        eq(style.color, "color(srgb 1 0 0)");
        child.style.color = "color-mix(in srgb, red 50%, lime, blue)";
        eq(style.color, "color(srgb 0.5 0.25 0.25)");
        child.style.color = "color-mix(in srgb, red 0%, blue 0%)";
        eq(style.color, "color(srgb 0.5 0 0.5 / 0)");
        child.style.color = "rgb(none, 2, 3)";
        eq(style.color, "color(srgb 0.5 0 0.5 / 0)");
        child.style.color = "inherit";
        eq(style.color, parent.style.color);
        child.style.color = "initial";
        eq(style.color, "rgb(0, 0, 0)");
        </script>"#,
    );
}

#[test]
fn inline_colors_keep_original_precision_until_the_attribute_is_replaced() {
    check(
        r#"<!doctype html><div></div><script>
        const el=document.querySelector('div');
        const live=getComputedStyle(el);
        el.style.color='hsl(from hsl(180 0 50%) h s l)';
        el.style.padding='2px';
        if(live.color!=='color(srgb 0.5 0.5 0.5)') throw live.color;
        if(el.getAttribute('style').indexOf('rgb(128, 128, 128)')<0) throw el.getAttribute('style');
        el.setAttribute('style','color: blue');
        if(live.color!=='rgb(0, 0, 255)' || el.style.color!=='blue') throw 'stale style';
        el.style.cssText='all: initial; color: color(display-p3 1.1 0 0)';
        if(live.color!=='color(display-p3 1.1 0 0)') throw 'all reset later declaration';
        el.removeAttribute('style');
        if(el.style.length || live.color!=='rgb(0, 0, 0)') throw 'removed style';
        </script>"#,
    );
}

#[test]
fn css_color_layers_composite_in_order_and_tree_functions_track_siblings() {
    check(
        r#"<!doctype html><section><p></p>text<b></b><!--x--></section><script>
        const el=document.querySelector("b"), live=getComputedStyle(el);
        el.style.color='color-layers(normal, rgba(255, 0, 0, 0.5), blue)';
        if (el.style.color!=='color-layers(rgba(255, 0, 0, 0.5), blue)' ||
            live.color!=='color(srgb 0.5 0 0.5)') throw 'layers ' + el.style.color + '/' + live.color;
        el.style.color='color-layers(multiply, red, blue)';
        if (live.color!=='color(srgb 0 0 0)') throw live.color;
        el.style.color='color-layers(screen, red, blue)';
        if (live.color!=='color(srgb 1 0 1)') throw live.color;
        if (CSS.supports('color','color-layers(multiply)') || CSS.supports('color','color-layers(red,)')) throw 'bad layers';
        el.style.color='alpha(from green / calc(sibling-index() / sibling-count()))';
        if (live.color!=='color(srgb 0 0.5019607843 0)') throw live.color;
        el.parentElement.append(document.createElement("i"), document.createElement("u"));
        if (live.color!=='color(srgb 0 0.5019607843 0 / 0.5)') throw 'tree '+live.color;
        </script>"#,
    );
}

#[test]
fn font_shorthand_roundtrips_ordering_priority_and_variant_overrides() {
    check(
        r#"<!doctype html><div style="font:800 40px serif"><p></p></div><script>
    const p=document.querySelector('p'), s=p.style, c=getComputedStyle(p);
    function eq(a,b) { if (a!==b) throw new Error(a+' != '+b); }
    s.font='normal condensed lighter italic 50%/1.2 Example Sans, serif';
    eq(s.font,'italic lighter condensed 50% / 1.2 Example Sans, serif');
    eq(c.font,'italic 700 condensed 20px / 24px Example Sans, serif');
    eq(c.fontWidth,'75%');
    s.fontVariantCaps='small-caps';
    eq(s.font,'italic small-caps lighter condensed 50% / 1.2 Example Sans, serif');
    s.fontVariantNumeric='tabular-nums';
    eq(s.font,''); eq(s.fontVariant,'small-caps tabular-nums');
    s.fontVariant='normal';
    s.setProperty('font-weight','650.5','important');
    eq(s.font,''); eq(c.fontWeight,'650.5');
    s.font='normal normal italic normal 10px/2em "New Century Schoolbook"';
    eq(s.font,'italic 10px / 2em New Century Schoolbook');
    eq(c.lineHeight,'20px');
    eq(s.getPropertyPriority('font-weight'),'');
    eq(CSS.supports('font','normal normal normal normal bold 10px serif'),false);
    eq(CSS.supports('font','italic oblique 10px serif'),false);
    eq(CSS.supports('font-family','serif, inherit'),false);
    eq(CSS.supports('font-style','oblique 95deg'),false);
    s.fontStyle='oblique calc(-120deg)';
    eq(c.fontStyle,'oblique -90deg');
    s.fontFamily='"Serif", "21st Century", Fantasy';
    eq(s.fontFamily,'"Serif", "21st Century", fantasy');
    </script>"#,
    );
}

#[test]
fn font_face_descriptor_lists_and_palette_rules_are_live_and_scoped() {
    check(
        r#"<!doctype html><style>
    @font-face {font-family: Test;src: local(inherit),url(test.woff2) format(woff2) tech(variations, color-COLRv1);font-stretch:75% 125%;ascent-override:92%}
    @font-palette-values --A { font-family: Test; base-palette: 1; base-palette: -1; override-colors: 2 #123; override-colors: 2 currentcolor }
    </style><p></p><script>
    function eq(a,b) { if (a!==b) throw new Error(a+' != '+b); }
    const rules=document.styleSheets[0].cssRules, face=rules[0], palette=rules[1];
    eq(face instanceof CSSFontFaceRule,true); eq(face.style.parentRule,face);
    eq(face.style.src.includes('local'),false);
    eq(face.style.getPropertyValue('src').includes('tech(variations, color-colrv1)'),true);
    eq(face.style.fontStretch,'75% 125%');
    face.style.setProperty('ascent-override','-1%');
    eq(face.style.ascentOverride,'92%');
    face.style.ascentOverride='81%'; eq(face.cssText.includes('81%'),true);
    eq(CSS.supports('ascent-override','10%'),false);
    eq(palette instanceof CSSFontPaletteValuesRule,true);
    eq(palette.name,'--A');eq(palette.fontFamily,'Test');
    eq(palette.basePalette,'1');eq(palette.overrideColors,'2 rgb(17, 34, 51)');
    const p=document.querySelector('p');
    p.style.fontPalette='palette-mix(in oklab, --A 25%, dark)';
    eq(p.style.fontPalette,'palette-mix(--A 25%, dark 75%)');
    eq(getComputedStyle(p).fontPalette,p.style.fontPalette);
    </script>"#,
    );
}

#[test]
fn typed_opacity_keeps_the_authored_percentage_across_cssom_reads() {
    check(
        r#"<!doctype html><div></div><script>
    const e=document.querySelector('div');
    e.attributeStyleMap.set('opacity',CSS.percent(25));
    if(e.style.opacity!=='0.25'||e.attributeStyleMap.get('opacity').unit!=='percent'||
       e.computedStyleMap().get('opacity').value!==0.25) throw 'opacity';
    e.setAttribute('style','opacity:0.5');
    if(e.attributeStyleMap.get('opacity').unit!=='number') throw 'stale unit';
    </script>"#,
    );
}

#[test]
fn media_lists_follow_their_owners_and_update_matching_rules() {
    check(
        r#"<!doctype html><style id="s" media="screen, print">
        @media print { #p { padding: 3px } }
        </style><p id="p"></p>
        <script>
        const node = document.getElementById('s'), sheet = node.sheet;
        const rule = sheet.cssRules[0], list = rule.media, media = sheet.media;
        const style = getComputedStyle(document.getElementById('p'));
        function eq(a,b){if (a!==b) throw Error(String(a)+' expected '+String(b));}
        eq(list instanceof MediaList,true); eq(list,rule.media);
        eq(list.mediaText, 'print'); eq(String(media),'screen, print');
        eq(media[2],undefined); eq(media.item(2),null); eq(0 in media,true);
        eq(style.paddingTop,'0px');
        list.appendMedium('SCREEN'); list.appendMedium('screen');
        eq(list.length,2); eq(list.item(1),'screen'); eq(rule.conditionText,'print, screen');
        eq(style.paddingTop,'3px');
        sheet.media='print'; eq(media.length,1); eq(node.getAttribute('media'),'screen, print');
        eq(style.paddingTop,'0px');
        node.setAttribute('media','screen'); eq(media[0],'screen'); eq(style.paddingTop,'3px');
        list.mediaText='print, print, screen'; list.deleteMedium('PRINT');eq(String(list),'screen');
        let error; try { list.deleteMedium('speech'); } catch(e){error=e.name}
        eq(error,'NotFoundError'); list.mediaText=null; eq(list.length,0);
        const constructed = new CSSStyleSheet({media:'print'});
        constructed.replaceSync('#p { margin-left:13px }');
        document.adoptedStyleSheets=[constructed]; constructed.media.appendMedium('screen');
        eq(style.marginLeft,'13px');
        sheet.deleteRule(0); list.mediaText='(min-width: 101px)';
        eq(rule.parentStyleSheet,null); eq(rule.conditionText,'(min-width: 101px)');
        eq(style.paddingTop,'0px');
        </script>"#,
    );
}

#[test]
fn container_conditions_select_independent_ancestors_and_resolve_units() {
    check(
        r#"<!doctype html><style>
        :root { font-size: 12px }
        #outer { container: layout / size; width: 400px; height: 160px; --flag: visible; }
        #inner { container: card / inline-size; width: 200px; font-size:20px; --threshold: 180px; }
        #theme { display:contents; container-name: palette; --scheme: night; --density: 2; }
        </style>
        <style id="s">
        @container card (inline-size <= 10em) { #subject { padding-top: 1px; } }
        @container (width >= 15rem) and (width > var(--threshold)) { #subject { padding-right: 2px; } }
        @container (width = 50cqw) and style(--flag: visible) { #subject { padding-bottom: 3px; } }
        @container card (width > 200px), layout (height = 160px) { #subject { padding-left: 4px; } }
        @container palette STYLE(--scheme: night) { #subject { margin-left: 6px; } }
        @container style((--density > 1) and (--scheme)) { #subject { margin-right: 7px; } }
        @container (width > 250px) { #subject { margin-top: 8px; } }
        @container not (color) { #subject { margin-bottom: 9px; } }
        </style>
        <div id="outer"><div id="inner"><div id="theme"><div id="subject"></div></div></div></div>
        <script>
        function eq(a,b){if (a!==b) throw Error(String(a)+' expected '+String(b));}
        const rules=document.getElementById('s').sheet.cssRules;
        const style = getComputedStyle(document.getElementById('subject'));
        eq(rules[3].conditions.length,2);eq(rules[3].conditions[1].name,'layout');
        eq(rules[3].conditions[0].query,'(width > 200px)');eq(rules[3].containerName,'');
        eq(rules[4].conditionText,'palette style(--scheme: night)');
        eq(rules[4].containerName,'palette');eq(rules[4].containerQuery,'style(--scheme: night)');
        eq(style.paddingTop,'1px');eq(style.paddingRight,'2px');
        eq(style.paddingBottom,'3px');eq(style.paddingLeft,'4px');
        eq(style.marginLeft,'6px');eq(style.marginRight,'7px');
        eq(style.marginTop,'0px');eq(style.marginBottom,'0px');
        document.getElementById('theme').style.setProperty('--scheme','day');
        eq(style.marginLeft,'0px');
        document.getElementById('inner').style.width='290px';
        eq(style.paddingTop,'0px');eq(style.paddingBottom,'0px');eq(style.marginTop,'8px');
        </script>"#,
    );
}

#[test]
fn legacy_list_types_stay_local_and_table_colors_follow_current_color() {
    check(
        r#"<!doctype html>
    <ol type="circle" id="o"><li>x</li></ol>
    <ul type="A" id="u"><li type="i" id="i">y</li></ul>
    <table id="t" style="color:teal"><thead id="h"><tr><td id="c" style="color:red">x</td></tr></thead></table>
    <script>
    const css=id=>getComputedStyle(document.getElementById(id));
    if(css("o").listStyleType!=="decimal" || css("u").listStyleType!=="disc" || css("i").listStyleType!=="lower-roman")throw 'wrong list type';
    if(css("t").borderColor!=="rgb(0, 128, 128)" || css("h").borderColor!=="rgb(0, 128, 128)" || css("c").borderColor!=="rgb(255, 0, 0)")throw 'wrong border color';
    </script>"#,
    );
}

#[test]
fn unitless_lengths_and_hashless_colors_are_scoped_to_quirky_declarations() {
    check(
        r#"
    <style>
        #sample { width:123; padding:1 2.5; color:0000ff; --n:3; height:calc(var(--n) * 7px) }
        @supports (width:12) and (color:0a0) { #sample { margin-left:-6 } }
    </style>
    <div id=sample style="background-color:abc; border-color:123 2ab"></div>
    <script>
        const elem = document.getElementById('sample');
        const style = getComputedStyle(elem);
        function eq(actual, expected) { if (actual !== expected) throw Error(actual+' != '+expected) }
        eq(style.width, '123px');
        eq(style.paddingRight, '2.5px');
        eq(style.marginLeft, '-6px');
        eq(style.height, '21px');
        eq(style.color, 'rgb(0, 0, 255)');
        eq(style.backgroundColor, 'rgb(170, 187, 204)');
        eq(style.borderTopColor, 'rgb(0, 1, 35)');
        eq(style.borderRightColor, 'rgb(0, 2, 171)');
        eq(CSS.supports('width','123'), false);
        eq(CSS.supports('(color: 0000ff)'), false);
        eq(document.styleSheets[0].cssRules[0].style.width, '123px');
        elem.style.width = 85;
        eq(elem.style.width, '85px');
        elem.style.setProperty('width', 'calc(55)');
        eq(elem.style.width, '85px');
        elem.style.cssText = 'padding:5; color:ff0000; border:4 solid abc';
        eq(elem.style.paddingLeft, '5px');
        eq(getComputedStyle(elem).color, 'rgb(255, 0, 0)');
        eq(elem.style.border, '');
    </script>"#,
    );
    check(
        r#"<!doctype html>
    <style>
        #sample { width:100px; width:123; color:green; color:ff0000 }
        @supports (width:12) { #sample { width:90px } }
    </style>
    <div id=sample style="width:20; color:abc"></div>
    <script>
        const elem = document.getElementById('sample');
        elem.style.width = 85;
        if (elem.style.width || elem.style.color || getComputedStyle(elem).width !== '100px'
            || getComputedStyle(elem).color !== 'rgb(0, 128, 0)') throw Error('quirks escaped');
    </script>"#,
    );
}

#[test]
fn preferred_aspect_ratios_keep_both_components_and_the_auto_flag() {
    check(
        r#"<!doctype html>
    <div id=test></div>
    <img width=400 height=250>
    <canvas width=20 height=60></canvas>
    <video height=10 width="100%"></video>
    <script>
        const el = document.getElementById('test');
        function eq(actual, expected) { if (actual !== expected) throw Error(actual+' != '+expected) }
        for (const [input, css] of [
            ['auto', 'auto'], ['1.5', '1.5 / 1'], ['16/9', '16 / 9'],
            ['auto 11', 'auto 11 / 1'], ['3 / 2 auto', 'auto 3 / 2'],
            ['0 / 1', '0 / 1'], ['15 / 0', '15 / 0']
        ]) {
            el.style.aspectRatio = input;
            eq(el.style.aspectRatio, css);
            eq(getComputedStyle(el).aspectRatio, css);
        }
        for (const input of ['auto 1 auto','-2 / 3','1 / -1','auto auto','1 auto / 2','3 / 4 / 5','10px / 3']) {
            eq(CSS.supports('aspect-ratio', input), false);
            el.style.aspectRatio = input;
            eq(el.style.aspectRatio, '15 / 0');
        }
        el.style.aspectRatio = 'calc(4 * 2) / sign(2em - 1px)';
        eq(getComputedStyle(el).aspectRatio, '8 / 1');
        eq(getComputedStyle(document.querySelector('img')).aspectRatio, 'auto 400 / 250');
        eq(getComputedStyle(document.querySelector('canvas')).aspectRatio, 'auto 20 / 60');
        eq(getComputedStyle(document.querySelector('video')).aspectRatio, 'auto');
    </script>"#,
    );
}

#[test]
fn html_table_rules_use_logical_edges_and_local_current_color() {
    check(
        r#"<!doctype html>
        <table border=1 rules=rows style="color: red; writing-mode: vertical-rl">
            <colgroup><col></colgroup>
            <tbody><tr><td style="color: blue">Data</td></tr></tbody>
        </table>
        <img align=bottom><iframe align=texttop></iframe>
        <script>
            function eq(actual, expected) { if (actual !== expected) throw Error(actual+' != '+expected) }
            const table = document.querySelector("table");
            function css(selector) { return getComputedStyle(document.querySelector(selector)) }
            eq(css('tr').borderRightStyle,'solid');
            eq(css('tr').borderLeftWidth,'1px');
            eq(css('td').borderStyle,'none');
            eq(css('table').borderStyle,'outset');
            table.setAttribute('rules','all');
            eq(css('td').borderStyle,'solid');
            eq(css('td').borderTopColor,'rgb(0, 0, 255)');
            table.setAttribute('rules','groups');
            eq(css('colgroup').borderTopStyle,'solid');
            eq(css('tbody').borderRightStyle,'solid');
            table.removeAttribute('border');
            eq(css('table').borderStyle,'hidden');
            eq(css('table').borderLeftWidth,'0px');
            eq(css('img').verticalAlign,'baseline');
            eq(css('iframe').verticalAlign,'text-top');
        </script>
    "#,
    );
}

#[test]
fn unknown_style_operands_invalidate_style_queries_without_affecting_media_logic() {
    check(
        r#"<!doctype html>
        <style>
          section { --a: yes; container: box / normal }
          @container style((unknown) or (--a: yes)) { label { color:red } }
          @container style(0 < 4px) { label { background-color:green } }
          @container style(0 = 0deg) { label { color:blue } }
          @media (unknown) or (width > 0px) { label { padding-left:2px } }
        </style>
        <section><label>test</label></section>
        <script>
            const style = getComputedStyle(document.querySelector('label'));
            if (style.color !== 'rgb(0, 0, 0)' || style.backgroundColor !== 'rgb(0, 128, 0)'
                || style.paddingLeft !== '2px' || getComputedStyle(document.querySelector('section')).container !== 'box')
                throw Error([style.color, style.backgroundColor, style.paddingLeft].join(','));
        </script>"#,
    );
}

#[test]
fn generic_monospace_uses_its_default_without_overriding_explicit_font_sizes() {
    check(
        r#"<!doctype html><pre><code id=normal>abc</code></pre>
        <div style="font-size:16px"><code id=px>abc</code></div>
        <div style="font-size:125%"><code id=scaled>abc</code></div>
        <code id=rem style="font-size:1rem">abc</code>
        <code id=neutral style="font-family:monospace,monospace">abc</code>
        <code id=multi style="font-family:Consolas,monospace">abc</code>
        <span id=em style="font:1em monospace; margin-left:2em">abc</span>
        <script>
            for (const [id,value] of Object.entries({normal:13,px:16,scaled:16.25,rem:16,neutral:16,multi:16,em:13})) {
                const actual = getComputedStyle(document.getElementById(id)).fontSize;
                if (actual !== value+'px') throw Error(id+' '+actual);
            }
            if (getComputedStyle(document.getElementById('em')).marginLeft !== '26px') throw 'wrong em';
        </script>"#,
    );
}

#[test]
fn flex_short_forms_and_legacy_aliases_share_cssom_and_the_cascade() {
    check(
        r#"<!doctype html><style>
      #box { display:-webkit-flex; -webkit-flex-flow:wrap column }
      #child { -webkit-flex: 2em 3; font-size:10px; -webkit-order: 2 }
    </style><div id=box><div id=child></div></div>
    <script>
      const box = document.getElementById('box'), child = box.firstElementChild;
      const s = child.style, live = getComputedStyle(child);
      function eq(a,b) { if (a !== b) throw Error(String(a)+' expected '+String(b)) }
      eq(getComputedStyle(box).display, 'flex');
      eq(getComputedStyle(box).flexFlow,'column wrap');
      eq(live.flex,'3 1 20px');
      eq(live.order,'2');
      eq(CSS.supports('-webkit-flex', '1 0 25%'),true);
      eq(CSS.supports('flex','1 4px 2'),false);
      eq(CSS.supports('flex','1 auto 1'),false);
      eq(CSS.supports('flex','1 0 fit-content(-10px)'),false);
      s.flex='none'; eq(s.flex,'0 0 auto'); eq(s.flexGrow,'0');
      s.webkitFlex = '7% 8'; eq(s.flex,'8 1 7%'); eq(live.flex,'8 1 7%');
      s.flexShrink = '2'; eq(s.getPropertyValue('-webkit-flex'),'8 2 7%');
      s.setProperty('flex','2 1 0','important'); eq(s.flex,'2 1 0px');
      eq(s.getPropertyPriority('flex-basis'),'important');
      s.removeProperty('flex'); eq(s.flexGrow,''); eq(live.flex,'3 1 20px');
      s.flex = '1'; eq(s.flexBasis,'0%');
      s.flex = '2 calc(1 + 2) 4em'; eq(s.flex,'2 calc(3) 4em'); eq(live.flex,'2 3 40px');
      s.flexBasis = 'content'; eq(live.flexBasis,'content');
      s.flex = 'fit-content(calc(10px + 0.5em)) 2'; eq(live.flex,'2 1 fit-content(15px)');
      s.flex = '1 stretch(50%)'; eq(live.flex,'1 1 stretch(50%)');
      s.flex = 'inherit'; eq(s.flex,'inherit'); eq(s.flexBasis,'inherit');
      s.flexFlow = 'row wrap'; eq(s.flexFlow,'wrap'); eq(s.flexDirection,'row');
      s.flexFlow = 'nowrap column'; eq(s.flexFlow,'column'); eq(s.flexWrap,'nowrap');
      s.flexFlow = 'nowrap'; eq(s.flexFlow,'row');
    </script>"#,
    );
}

#[test]
fn automatic_minimum_resolves_against_the_generated_box_tree() {
    let mut page = hayate::js::ScriptPage::parse(
        r#"<!doctype html><div id=outer><div id=parent style="display:grid">
        <div id=items style="display:contents"><span id=child></span></div>
        <div id=positioned style="position:absolute"></div></div></div>"#,
        hayate::js::Limits::default(),
    );
    let result = page
        .evaluate(
            r#"
        const min = id => getComputedStyle(document.getElementById(id)).minWidth;
        const values = ['outer','parent','items','child','positioned'].map(min);
        document.querySelector('#outer').style.display = 'none';
        values.push(min('child'));
        document.querySelector('#outer').style.display = 'block';
        document.querySelector('#parent').style.display = 'flex';
        values.push(min('child'));
        values.join()
    "#,
        )
        .unwrap();
    assert_eq!(
        result,
        hayate::js::Value::String("0px,0px,0px,auto,0px,0px,auto".into())
    );
}

#[test]
fn size_containment_tracks_logical_axes_and_canonical_cssom_values() {
    check(
        r#"<!doctype html><style>
        #box { font-size:10px; contain:paint style layout size; contain-intrinsic-size:auto 12em 3em }
        #vertical { writing-mode:vertical-rl; contain:layout inline-size; contain-intrinsic-inline-size:48px; contain-intrinsic-block-size:90px }
        </style><body><div id=box></div><div id=vertical></div>
        <script>
        const box = document.getElementById('box'), css = getComputedStyle(box);
        if(css.contain !== 'size layout style paint' || css.containIntrinsicSize !== 'auto 120px 30px' ||
            css.containIntrinsicWidth !== 'auto 120px' || css.containIntrinsicBlockSize !== '30px')
            throw Error([css.contain,css.containIntrinsicSize,css.containIntrinsicWidth,css.containIntrinsicBlockSize]);
        const vertical = getComputedStyle(document.getElementById('vertical'));
        if(vertical.contain !== 'inline-size layout' || vertical.containIntrinsicSize !== '90px 48px')
            throw Error([vertical.contain,vertical.containIntrinsicSize]);
        box.style.contain = 'paint size layout';
        box.style.containIntrinsicSize = 'auto none 0';
        if(box.style.contain !== 'size layout paint' || box.style.containIntrinsicWidth !== 'auto none' ||
            box.style.containIntrinsicHeight !== '0px') throw Error(box.style.cssText);
        for (const text of ['layout paint layout','inline-size size','none style','strict size','style / size']) {
            if (CSS.supports('contain',text)) throw Error(text);
        }
        for (const text of ['auto','auto 20%','1px auto','-1px','10 2px','0%','1px 2px 3px']) {
            if (CSS.supports('contain-intrinsic-size',text)) throw Error(text);
        }
        </script>"#,
    );
}

#[test]
fn grid_lines_and_areas_expand_and_serialize_without_losing_names() {
    check(
        r#"<!doctype html><div></div><script>
        const el=document.querySelector('div'), s=el.style;
        s.gridArea='header / 2 nav / header / span 1 footer';
        if(s.gridRow!=='header' || s.gridColumn!=='2 nav / span footer') throw s.cssText;
        s.gridColumnEnd='auto';
        if (s.gridArea!=='header / 2 nav') throw s.gridArea;
        s.gridTemplateAreas='"a a" "b ..."';
        if(getComputedStyle(el).gridTemplateAreas!=='"a a" "b ."') throw s.gridTemplateAreas;
        if (CSS.supports('grid-row','1.0') || CSS.supports('grid-area','a / inherit') ||
            CSS.supports('grid-column','span -3') || CSS.supports('grid-auto-columns','1fr [line]')) throw 'grammar';
        s.gridAutoFlow='dense row';
        if(getComputedStyle(el).gridAutoFlow!=='dense') throw s.cssText;
    </script>"#,
    );
}

#[test]
fn decorations_columns_and_counters_preserve_units_and_priority() {
    check(
        r#"<!doctype html><div style="font-size:20px"><span></span></div><script>
        const el=document.querySelector('div'), s=el.style;
        s.setProperty('text-decoration','blue overline underline dotted 0.2em','important');
        if(s.textDecorationLine!=='underline overline'||s.getPropertyPriority('text-decoration-color')!=='important') throw s.cssText;
        if(getComputedStyle(el).textDecoration!=='underline overline 4px dotted rgb(0, 0, 255)') throw getComputedStyle(el).textDecoration;
        s.columns='3 2em / 4em';
        if(getComputedStyle(el).columns!=='40px 3 / 80px') throw getComputedStyle(el).columns;
        s.counterReset='Section reversed(chapter) item -1';
        s.counterIncrement='Section item 2';
        if(s.counterReset!=='Section 0 reversed(chapter) item -1'||s.counterIncrement!=='Section 1 item 2') throw s.cssText;
        if(CSS.supports('counter-set','inherit 3')||CSS.supports('text-decoration','red underline green')) throw 'invalid';
        s.widows='4'; s.breakAfter='avoid-column';
        const child=getComputedStyle(el.firstElementChild);
        if(child.widows!=='4'||child.breakAfter!=='auto') throw 'inheritance';
    </script>"#,
    );
}

#[test]
fn border_axes_shorthand_and_logical_resolution() {
    check(
        r#"<!doctype html><div></div><script>
        const el=document.querySelector('div'), s=el.style;
        s.borderRadius='10px 20px / 5px 6px 7px';
        if(s.borderBottomRightRadius!=='10px 7px'||s.borderRadius!=='10px 20px / 5px 6px 7px') throw s.cssText;
        s.borderImage='fill 20% 30% / 2 / 3px round';
        if(s.borderImageSlice!=='20% 30% fill'||s.borderImageWidth!=='2') throw s.cssText;
        s.border='red solid 2px';
        if(s.borderLeftStyle!=='solid'||s.borderImageSlice!=='100%'||s.border!=='2px solid red') throw s.cssText;
        s.direction='rtl'; s.scrollPaddingInline='5px 10px'; s.scrollSnapType='x proximity';
        const cs=getComputedStyle(el);
        if(cs.scrollPaddingRight!=='5px'||cs.scrollPaddingInline!=='5px 10px'||cs.scrollSnapType!=='x') throw s.cssText;
        if(CSS.supports('border-block-start-style','solid dashed')||CSS.supports('border-image','1 / / 1%')) throw 'invalid';
    </script>"#,
    );
}

#[test]
fn grid_template_merges_named_lines_and_grid_resets_implicit_tracks() {
    check(
        r#"<!doctype html><div></div><script>
        const s=document.querySelector('div').style;
        s.gridTemplate='[start] "a a" 32px [end] [next] "b c" / 1fr 2fr';
        if(s.gridTemplateRows!=='[start] 32px [end next] auto' ||
            s.gridTemplateAreas!=='"a a" "b c"' || !s.cssText.startsWith('grid-template:')) throw s.cssText;
        s.grid='10px / dense auto-flow 3em';
        if(s.gridAutoFlow!=='column dense'||s.gridAutoColumns!=='3em'||s.gridTemplateAreas!=='none') throw s.cssText;
        s.grid='auto-flow 8px / 1fr';
        if(s.gridAutoColumns!=='auto'||s.gridAutoRows!=='8px'||s.gridAutoFlow!=='row') throw s.cssText;
        const saved=s.cssText;
        for(const invalid of ['initial / auto','1fr /','"x" / repeat(2, 10px)','auto-flow / auto-flow']){
            s.grid=invalid;
            if(s.cssText!==saved || CSS.supports('grid',invalid)) throw invalid;
        }
        </script>"#,
    );
}

#[test]
fn vertical_alignment_round_trips_and_resolves_relative_units() {
    check(
        r#"<!doctype html><div style="font-size:20px"></div><script>
        const el = document.querySelector('div'), s = el.style;
        s.verticalAlign='0px baseline';
        if (s.verticalAlign!=='baseline'||s.baselineShift!=='0px') throw s.cssText;
        s.verticalAlign='0.5em middle first';
        if (s.verticalAlign!=='first middle 0.5em'||s.alignmentBaseline!=='middle'||
            getComputedStyle(el).verticalAlign!=='first middle 10px') throw s.cssText;
        s.baselineShift='super';
        if (s.verticalAlign!=='first middle super'||CSS.supports('vertical-align','super 1em')) throw s.cssText;
        s.lineHeight='calc(1px - 2em)';
        if (getComputedStyle(el).lineHeight!=='0px') throw s.cssText;
        s.flex='1 1 calc(10px + (sign(20cqw - 10px) * 5px))';
        if (s.flex!=='1 1 calc(10px + (5px * sign(20cqw - 10px)))') throw s.cssText;
        </script>"#,
    );
}

#[test]
fn intrinsic_sizes_are_scoped_to_auto_repeat() {
    check(
        r#"<script>
        for (const axis of ['grid-template-columns', 'grid-template-rows']) {
            for (const size of ['auto', 'min-content', 'max-content', 'fit-content(40px)', 'minmax(auto, max-content)']) {
                const value = 'repeat(auto-fill, [start] ' + size + ' 20px)';
                if (!CSS.supports(axis, value) || CSS.supports(axis, 'auto ' + value)) throw Error(value);
            }
            if (CSS.supports(axis, 'repeat(auto-fit, 1fr)')) throw Error(axis);
        }
    </script>"#,
    );
}

#[test]
fn grid_places_leading_implicit_tracks_before_named_explicit_lines() {
    check(
        r#"<style>
        #grid { display:grid; width:1px; height:1px;
                grid-template-columns:[a] 3px [b]; grid-template-rows: [c] 5px;
                grid-auto-columns: 7px 9px; }
        #item { grid-column:span 2 / 1; grid-row:auto / 1; height:10px; }
    </style><div id="grid"><div id="item"></div></div>
    <script>
        const style = getComputedStyle(document.getElementById('grid'));
        if (style.gridTemplateColumns !== '7px 9px [a] 3px [b]') throw Error(style.gridTemplateColumns);
        if (style.gridTemplateRows !== '10px [c] 5px') throw Error(style.gridTemplateRows);
    </script>"#,
    );
}

#[test]
fn auto_repeat_serializes_expanded_line_names_even_on_collapsed_tracks() {
    check(
        r#"<style>
        #grid { display:grid; width:30px; grid-template-columns:repeat(auto-fit, [a] 10px [b]); }
    </style><div id="grid"><div></div></div>
    <script>
        const columns = getComputedStyle(document.getElementById('grid')).gridTemplateColumns;
        if (columns !== '[a] 10px [b a] 0px [b a] 0px [b]') throw Error(columns);
    </script>"#,
    );
}

#[test]
fn cssom_normalizes_nth_and_attribute_rules_and_drops_invalid_selectors() {
    check(
        r#"<!doctype html>
        <style id="s">
            div:nth-child(n- 1 2) {}
            :nth-child(1n + 0 of .a, .b) {}
            [data-key=x/**/i] { color: green }
            [foo=bar s i] {}
            :is( h1 , h2 ):nth-of-type(-1N - 2) {}
            @media all { :nth-child(+ n) {} .valid {} }
        </style>
        <div data-key=X></div>
        <script>
          const rules = document.getElementById('s').sheet.cssRules;
          function eq(a,b) { if (a !== b) throw String(a) + ' vs ' + b; }
          eq(rules.length, 4);
          eq(rules[0].selectorText, ':nth-child(n of .a, .b)');
          eq(rules[1].selectorText, '[data-key="x" i]');
          eq(rules[2].selectorText, ':is(h1, h2):nth-of-type(-n-2)');
          eq(rules[3].cssRules.length, 1);
          eq(getComputedStyle(document.querySelector('div')).color, 'rgb(0, 128, 0)');
          rules[0].selectorText = 'li:nth-child(99999999999999999999n - 99999999999999999999)';
          eq(rules[0].selectorText, 'li:nth-child(2147483647n-2147483648)');
          rules[2].selectorText = ':nth-last-child(0n+3)';
          eq(rules[2].selectorText, ':nth-last-child(3)');
          rules[2].selectorText = '[bad=flag i s]';
          eq(rules[2].selectorText, ':nth-last-child(3)');
        </script>
    "#,
    );
}

#[test]
fn heading_selectors_update_with_offsets_and_cross_shadow_hosts() {
    check(
        r#"<!doctype html>
        <style>section:has(:heading(3)) {color: green}</style>
        <section headingoffset="1"><h1 aria-level="4">text</h1></section>
        <script>
          const section = document.querySelector("section"), h1 = document.querySelector("h1");
          if (!h1.matches(":heading(2, 8)") || h1.matches(":heading(1)")) throw "offset";
          if (document.createElementNS("urn:foreign", "h1").matches(":heading")) throw "foreign";
          if (CSS.supports("selector(:heading(1.0))") || CSS.supports("selector(:heading(1,))")) throw "grammar";
          h1.headingOffset = 1;
          if (getComputedStyle(section).color !== "rgb(0, 128, 0)") throw "dynamic";
          h1.headingReset = true;
          if (!h1.matches(":heading(2)") || !h1.hasAttribute("headingreset")) throw "reset";
          const root = section.attachShadow({mode:"open"});
          const heading = root.appendChild(document.createElement("h6"));
          if (!heading.matches(":heading(7)")) throw "host";
          section.headingOffset = 100;
          if (!heading.matches(":heading(9)") || heading.matches(":heading(106)")) throw "limit";
        </script>
    "#,
    );
}

#[test]
fn class_prefix_matches_complete_dash_runs_and_invalidates_descendant_styles() {
    check(
        r#"<!doctype html>
        <style>.card-* i { color: red }</style>
        <div class="card--title card-"><i></i></div>
        <script>
          const card = document.querySelector("div"), icon = document.querySelector("i");
          if (card.matches(".card-*") || !card.matches(".card--*")) throw "hyphens";
          if (CSS.supports("selector(.card*)") || CSS.supports("selector(.card-**)")) throw "grammar";
          if (getComputedStyle(icon).color === "rgb(255, 0, 0)") throw "initial";
          card.classList.add("card-é");
          if (getComputedStyle(icon).color !== "rgb(255, 0, 0)") throw "ancestor";
          if (!document.body.matches(":has(.card-*)") || card.matches(".CARD-*")) throw "case";
        </script>
    "#,
    );
}

#[test]
fn namespace_rules_resolve_within_the_declaring_stylesheet() {
    check(
        r#"<!doctype html>
        <style id="sheet">
          @namespace h "http://www.w3.org/1999/xhtml";
          @namespace x url("urn:a");
          h|div[x|state="on" i] { color: red }
          @media all { h|div:is([x|state="ON" s]) {opacity: .75} }
          h|div[missing|attr] { left: 1px }
        </style>
        <style>@namespace x "urn:b"; div[x|state="ON"] { color:blue }</style>
        <style>@namespace url("http://www.w3.org/2000/svg"); div { color: lime } *|div {width: 23px}</style>
        <div id="d"></div>
        <script>
          const d = document.querySelector("div");
          d.setAttributeNS("urn:a", "q:state", "ON");
          const rules = document.querySelector("style").sheet.cssRules;
          if (rules.length !== 4 || rules[1].type !== CSSRule.NAMESPACE_RULE ||
              !(rules[1] instanceof CSSNamespaceRule) || rules[1].prefix !== 'x' ||
              rules[1].namespaceURI !== 'urn:a') throw 'namespace declaration';
          function test(color) {
            const s = getComputedStyle(d);
            if (s.color !== color || s.opacity !== '0.75' || s.width !== '23px')
              throw [s.color, s.opacity, s.width].join('/');
          }
          test('rgb(255, 0, 0)');
          d.setAttributeNS('urn:b','state','ON');
          test('rgb(0, 0, 255)');
          let error;
          try { d.matches("h|div"); } catch(e) { error=e.name; }
          if (error !== 'SyntaxError' || !d.matches('[*|state]') || d.matches('[|state]')) throw 'querySelector scope';
        </script>
    "#,
    );
}
