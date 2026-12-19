// Run with Node and Playwright available. Only a temporary Chrome profile is used.
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {pathToFileURL} = require('node:url');
const {chromium} = require('playwright');

async function check(page) {
  const errors = [];
  page.on('pageerror',error=>errors.push(error.message));
  await page.goto(pathToFileURL(join(__dirname,'index.html')).href);
  const click = id=>page.click('#'+id);
  const choose = (key,value)=>page.click(`[data-key="${key}"][data-value="${value}"]`);
  const at = n=>page.waitForFunction(expected=>step===expected,n);
  const next = ()=>click('next');
  const rust = readFileSync(join(__dirname,'../../src/browser/settings.rs'),'utf8');
  const fields = rust.split('pub struct Settings {')[1].split('}')[0];
  const names = [...fields.matchAll(/pub (\w+):/g)].map(m=>m[1]);
  assert.deepEqual(await page.evaluate(()=>Object.keys(defaults).sort()),names.sort());
  assert.equal(await page.evaluate(()=>fontList),readFileSync(join(__dirname,'../../src/fonts/google-fonts.tsv'),'utf8').trim());
  await page.waitForFunction(()=>Object.values(sounds).every(a=>a.readyState>=3));
  await click('audio');
  await click('start');
  await page.waitForFunction(()=>sounds.flight.currentTime>0 && document.querySelector('.flight'));
  await click('audio');
  assert(await page.evaluate(()=>Object.values(sounds).every(a=>a.paused)));
  await page.waitForSelector('.flight',{state:'detached'});
  // With normal motion, changing guides and moving between steps stays interactive.
  const ready = expected=>page.waitForFunction(n=>step===n && !$('#setup').inert &&
    !$('canvas:not(#water),.flight') && document.activeElement===$('h2'),expected);
  // Sample both slide directions without relying on frame timing.
  const directions = await page.evaluate(async()=>{
    const readShift = (animation,index)=>{
      const transform=animation.effect.getKeyframes()[index].transform;
      return Math.sign(new DOMMatrix(transform).m41);
    };
    const results=[];
    for (const target of [2,1]) {
      const change=go(target);
      const [exit]=$('.pane').getAnimations();
      const leaving=readShift(exit,1);
      exit.finish();
      await change;
      const [enter]=$('.pane').getAnimations();
      results.push([leaving,readShift(enter,0)]);
      enter.finish();
    }
    return results;
  });
  assert.deepEqual(directions,[[-1,1],[1,-1]]);
  // Turning motion off mid-slide should complete the navigation and unlock the form.
  await page.evaluate(()=>{ $('#next').click(); $('#motion').click(); });
  await at(2);
  assert(await page.evaluate(()=>!$('#setup').inert && !$('.pane').getAnimations().length));
  await click('back');
  await at(1);
  await click('motion');
  await click('audio');
  for (const guide of [0,1,2,3]) {
    if (guide===3) await click('alone');
    else {
      await choose('assistant_avatar',guide);
      assert(await page.evaluate(()=>[...document.querySelectorAll('.companions img')]
        .every(img=>!img.getAnimations().length && getComputedStyle(img).transform==='none')));
      await next();
    }
    await ready(2);
    assert.equal(await page.locator('h2 img').count(),guide===3?0:1);
    if (guide!==3) assert.match(await page.getAttribute('h2 img','src'),new RegExp('guide-'+guide+'[.]png$'));
    await click('back');
    await ready(1);
  }
  await page.waitForFunction(()=>touches.every(id=>sounds[id].currentTime>0));
  await click('audio');
  await choose('assistant_avatar',0);
  await page.emulateMedia({reducedMotion:'reduce'});
  await page.waitForSelector('html.still');
  // Measure text centres rather than the heading box, which spans the grid.
  for (const [width,height] of [[320,680],[390,844],[640,360],[1024,680],[1280,800]]) {
    await page.setViewportSize({width,height});
    const positions = await page.evaluate(()=>{
      const rows = steps.map((_,index)=>{
        go(index+1);
        $('.pane').scrollTop=500;
        const centres = ['#dots','h2 span','#back',next.hidden?'#save':'#next'].map(id=>{
          const b=$(id).getBoundingClientRect();
          return [Math.round(b.x+b.width/2),Math.round(b.y+b.height/2)];
        });
        return [centres,document.documentElement.scrollHeight-innerHeight];
      });
      go(1);
      return rows;
    });
    for (const [centres,overflow] of positions) {
      assert.deepEqual(centres,positions[0][0],'controls moved at width '+width);
      assert.equal(overflow,0);
    }
  }
  await choose('assistant_avatar',1);
  await page.fill('#name','かぜ');
  await next();
  await choose('theme','dark');
  await next();
  await choose('font','line');
  await next();
  await choose('zoom',125);
  await next();
  await choose('tab_bar_position','right');
  await page.fill('[data-number=vertical_tab_width]','481');
  await next();
  await at(5);
  await page.fill('[data-number=vertical_tab_width]','375');
  await next();
  await choose('show_full_url',true);
  assert.equal(await page.innerText('#address'),'https://example.org/guide/start');
  await next();
  await choose('bookmarks_bar','always');
  await choose('bookmark_bar_compact',true);
  await next();
  await page.selectOption('#search_engine','hesearch');
  await choose('hesearch_post',true);
  assert.match(await page.innerText('#request'),/^POST/);
  await page.selectOption('#search_engine','custom');
  for (const invalid of ['https://example.org/%s','https://example.org/?q=%s%s','file:///tmp?q=%s']) {
    await page.fill('#template',invalid);
    await next();
    await at(8);
    assert(await page.isVisible('#feedback'));
  }
  await page.fill('#template','https://example.org/?q=%s');
  await next();
  await choose('ai','local');
  await choose('assistant_ctrl_enter',true);
  await next();
  await choose('tab_limit',128);
  await next();
  await choose('https_only',true);
  await next();
  await page.fill('#language','ja-jp');
  await page.fill('#time_zone','Unknown/City');
  await next();
  await at(12);
  await page.fill('#time_zone','Asia/Tokyo');
  await next();
  await page.click('[data-edit="4"]');
  await choose('zoom',150);
  await next();
  await at(13);
  await click('save');
  const [file] = await Promise.all([page.waitForEvent('download'),click('export')]);
  const profile = JSON.parse(readFileSync(await file.path(),'utf8'));
  assert.equal(profile.vertical_tab_width,375);
  assert.equal(profile.assistant_name,'かぜ');
  assert.equal(profile.language,'ja-JP');
  assert.equal(profile.zoom,150);
  assert.equal(profile.local_assist,true);
  await page.reload();
  assert.deepEqual(await page.evaluate(()=>prefs),profile);
  await page.setViewportSize({width:320,height:680});
  await click('start');
  await click('alone');
  assert.equal(await page.locator('h2 img').count(),0);
  for (let i=2;i<=13;i++) {
    await at(i);
    assert(await page.evaluate(()=>[...document.querySelectorAll('button, input, select')].every(el=>{
      const box = el.getBoundingClientRect();
      return !box.width || (box.left>=0 && box.right<=innerWidth);
    })), 'overflow on step '+i);
    if (i<13) await next();
  }
  assert.deepEqual(errors,[]);
}

(async()=>{
  const browser = await chromium.launch({channel:'chrome'});
  try {
    const page = await browser.newPage({locale:'ja-JP'});
    page.setDefaultTimeout(8000);
    await check(page);
    console.log('Setup checks passed');
  } finally {await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1});
