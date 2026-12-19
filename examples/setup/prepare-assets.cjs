// Regenerate the offline artwork and PCM samples used by the built-in page.
// Requires Chrome, Playwright and ffmpeg. No profile or network access is needed.
const {chromium}=require('playwright');
const {execFileSync}=require('node:child_process');
const {join}=require('node:path');
const {pathToFileURL}=require('node:url');
const asset=name=>join(__dirname,'../../src/browser/internal/setup',name);
(async()=>{
  const browser=await chromium.launch({channel:'chrome'});
  try {
    const page=await browser.newPage({viewport:{width:1440,height:900}});
    await page.goto(pathToFileURL(join(__dirname,'index.html')).href);
    await page.addStyleTag({content:'*,*::before,*::after {animation:none!important;transition:none!important} main,.tools,#cursor,#water {display:none!important}'});
    for(const theme of ['light','dark']) {
      await page.evaluate(theme=>document.documentElement.className=theme,theme);
      await page.setViewportSize({width:1440,height:900});
      await page.screenshot({path:asset(theme+'.jpg'),quality:96});
      await page.setViewportSize({width:540,height:1080});
      await page.screenshot({path:asset(theme+'-portrait.jpg'),quality:96});
    }
    // Clip the original texture using the same polygons as the SVG flight.
    await page.addStyleTag({content:`
      html,body {background:transparent!important}
      .sky {display:none}
      body>.bird {width:398px;height:330px;position:fixed;top:0;left:0}
      body>.bird .folds {display:inline}
    `});
    for (const [i,name] of ['logo','far','body','near'].entries()) {
      await page.evaluate(index=>{
        document.querySelector('body>.bird')?.remove();
        const bird=document.querySelector('.mark .bird').cloneNode(true);
        bird.querySelectorAll('use').forEach((use,i)=>{if(i!==index)use.remove()});
        document.body.append(bird);
      },i);
      await page.locator('body>.bird').screenshot({path:asset(name+'.png'),omitBackground:true});
    }
  } finally {await browser.close()}
  for (const id of ['flight','glow','touch','touch-b','touch-c']) {
    execFileSync('ffmpeg',['-y','-loglevel','error','-i',join(__dirname,'audio',id+'.ogg'),
      '-ar','24000','-ac',id.startsWith('touch')?'1':'2','-c:a','pcm_s16le',asset(id+'.wav')]);
  }
})().catch(e=>{console.error(e);process.exitCode=1});
