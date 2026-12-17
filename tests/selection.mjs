// Exercise the isolated WebView2 preview with real keyboard and mouse events.
import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { setTimeout as wait } from 'node:timers/promises'

const socket = new WebSocket(process.argv[2])
await new Promise(resolve => socket.onopen = resolve)
let id = 0
function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    socket.onmessage = ({data}) => {
      const msg = JSON.parse(data)
      if (msg.id === id) msg.error ? reject(Error(msg.error.message)) : resolve(msg.result)
    }
    socket.send(JSON.stringify({id: ++id, method, params}))
  })
}
async function read(expression) {
  const {result, exceptionDetails} = await send('Runtime.evaluate', {expression, returnByValue:true})
  if (exceptionDetails) throw Error(exceptionDetails.exception.description)
  return result.value
}
const find = s => 'document.querySelector(' + JSON.stringify(s) + ')'
async function click(selector) {
  const {x,y} = await read('(()=>{const e=' + find(selector) + ';e.scrollIntoView({block:"nearest"});const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()')
  for (const type of ['mousePressed','mouseReleased'])
    await send('Input.dispatchMouseEvent', {type,x,y,button:'left',clickCount:1})
  await wait(200)
}
async function key(key, windowsVirtualKeyCode, modifiers = 0) {
  for (const type of ['keyDown','keyUp'])
    await send('Input.dispatchKeyEvent', {type,key,code:key,windowsVirtualKeyCode,modifiers,
      text:type==='keyDown' && key==='Enter' ? '\r' : ''})
  await wait(200)
}
async function shot(name) {
  const {data} = await send('Page.captureScreenshot')
  writeFileSync(process.argv[3]+'/'+name+'.png',Buffer.from(data,'base64'))
}
async function selected(id) {
  const state = await read(`(()=>{
    const list=document.querySelector('.list'), row=list.querySelector('article.active')
    const box=list.getBoundingClientRect(), r=row?.getBoundingClientRect()
    return [row?.id, document.activeElement===list, r?.top, r?.bottom, box.top, box.bottom]
  })()`)
  console.log('row, focused, row bounds, list bounds',JSON.stringify(state))
  assert.equal(state[0],'item-'+id)
  assert.ok(state[1] && state[2]>=state[4]-1 && state[3]<=state[5]+1)
}
async function lastPage() {
  await click('#item-1')
  for(let i=0;i<3;i++) await key('End',35)
  await selected(115)
}
async function ready() {
  for (let i = 0; i < 200; i++) {
    try {
      if (await read("document.readyState==='complete' && document.querySelectorAll('article').length===50"))
        return
    } catch {}
    await wait(100)
  }
  throw Error('app did not finish its first history paint')
}
async function reload() {
  await read('window.__selectionTestMarker=1')
  await send('Page.reload')
  for (let i = 0; i < 200; i++) {
    try {
      if (await read("typeof window.__selectionTestMarker==='undefined' && document.readyState==='complete' && document.querySelectorAll('article').length===50")) {
        await wait(400)
        return
      }
    } catch {}
    await wait(100)
  }
  throw Error('app did not paint history after reload')
}
async function test(name, run) {
  await reload()
  try {
    await run()
    console.log('PASS',name)
  } catch (error) {
    process.exitCode=1
    console.log('FAIL',name,error.message)
  }
}
const copied = () => read("document.querySelector('.toast')?.textContent.includes('复制到内存')")
// Let the first navigation and window activation settle before reloading or clicking.
await ready()
await wait(600)
await test('category switch latency and results',async()=>{
  const timings=[]
  for(let round=0;round<3;round++){
    for(const [label,count,first] of [['文字',50,1],['图片',5,2],['已固定',1,11],['全部记录',50,1]]){
      await read(`(()=>{
        window.switchMs=null
        document.querySelector('nav').addEventListener('click',()=>{
          const start=performance.now()
          const check=()=>{
            const list=document.querySelector('.list')
            if(list.querySelectorAll('article').length===${count} && list.querySelector('article')?.id==='item-${first}' &&
              !!list.querySelector('#item-2')===${label==='图片'||label==='全部记录'})
              window.switchMs=Math.round(performance.now()-start)
            else if(performance.now()-start<500) requestAnimationFrame(check)
          }
          requestAnimationFrame(check)
        },{once:true,capture:true})
      })()`)
      await click('nav [title="'+label+'"]')
      const ms=await read('window.switchMs')
      assert.notEqual(ms,null,label)
      timings.push(ms)
    }
  }
  console.log('category ms (text, images, pinned images, all)',JSON.stringify(timings))
  assert.ok(timings.sort((a,b)=>a-b)[6]<80)
})
await test('last row, F3, Enter, second Delete',async()=>{
  await lastPage()
  await key('Delete',46)
  await click('dialog .primary')
  await shot('last-delete')
  await selected(114)
  await key('Enter',13)
  assert.ok(await copied())
  await key('F3',114)
  assert.match(await read("document.querySelector('pre').textContent"),/^设计记录 114 /)
  await shot('last-f3')
  await key('Escape',27)
  await key('Delete',46)
  await click('dialog .primary')
  assert.ok(await read("!document.querySelector('#item-114') && !!document.querySelector('#item-1')"))
  await selected(113)
})
await test('pause button, Down, Enter',async()=>{
  await click('.status')
  await key('ArrowDown',40)
  await key('Enter',13)
  await shot('paused-enter')
  console.log(await read("[document.activeElement.title,document.querySelector('.status').title,document.querySelector('.toast')?.textContent]"))
  await selected(5)
  assert.equal(await read("document.querySelector('.status').title"),'已暂停')
  assert.ok(await copied())
})
await test('compact list navigation',async()=>{
  await click('.layout-toggle')
  await click('#item-2')
  await key('ArrowDown',40)
  await selected(3)
  await click('.layout-toggle')
  await key('ArrowLeft',37)
  await selected(2)
})
await test('image gallery, hover and full preview',async()=>{
  await click('.layout-toggle')
  await click('nav [title="图片"]')
  assert.ok(await read("!!document.querySelector('.gallery:not(.compact)')"))
  const point=await read(`(()=>{
    const r=document.querySelector('#item-7 .thumb').getBoundingClientRect()
    return {x:r.left+r.width/2,y:r.top+r.height/2}
  })()`)
  await send('Input.dispatchMouseEvent',{type:'mouseMoved',...point})
  await wait(450)
  assert.ok(await read("!!document.querySelector('#item-2.active') && document.querySelector('.peek img').naturalWidth===1020"))
  await key('Escape',27)
  assert.ok(await read("!document.querySelector('.peek,.toast')"))
  await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:10,y:10})
  await send('Input.dispatchMouseEvent',{type:'mouseMoved',...point})
  await wait(450)
  await key('F3',114)
  assert.equal(await read("document.querySelector('.detail img').naturalHeight"),1656)
})
await test('category navigation, Home and End',async()=>{
  await click('nav [title="文字"]')
  await key('ArrowDown',40)
  await key('Enter',13)
  assert.ok(await read("!!document.querySelector('nav [title=文字].on')"))
  assert.ok(await copied())
  await click('.status')
  await key('Home',36)
  await selected(1)
  await click('.status')
  await key('End',35)
  assert.ok(await read("document.activeElement.matches('.list')"))
})
await test('batch deletion then reload with surviving ID',async()=>{
  await lastPage()
  await click('[title="多选"]')
  await click('#item-114')
  await click('#item-115')
  await click('footer button:nth-child(2)')
  await click('dialog .primary')
  await selected(113)
  await click('footer button:first-child')
  await selected(113)
  assert.ok(await read("!!document.querySelector('#item-113 .pinned')"))
})
await test('unpin while filtered, empty selection',async()=>{
  await click('nav [title="已固定"]')
  await click('#item-11')
  await key('F3',114)
  await click('footer button:first-child')
  await click('dialog .primary')
  await selected(6)
  await click('[title="多选"]')
  await click('.batch button')
  await click('footer button:first-child')
  await click('dialog .primary')
  await key('F3',114)
  await key('Enter',13)
  await key('Delete',46)
  assert.ok(await read("!document.querySelector('article,.detail,dialog[open],footer button:enabled,.list[aria-activedescendant]')"))
  assert.ok(!await copied())
})
await test('Tab, button Enter, editing and composition',async()=>{
  await click('.search input')
  await key('Tab',9)
  assert.ok(await read("document.activeElement.matches('.status')"))
  await key('Enter',13)
  assert.equal(await read("document.querySelector('.status').title"),'已暂停')
  await click('.search input')
  await send('Input.insertText',{text:'设计'})
  await wait(220)
  await key('Home',36)
  await key('Delete',46)
  await wait(220)
  assert.equal(await read('document.activeElement.value'),'计')
  await read("document.activeElement.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true}))")
  await key('Enter',13)
  assert.ok(!await copied())
  await read("document.activeElement.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true}))")
  await key('ArrowDown',40)
  assert.ok(await read("document.activeElement.matches('.search input')"))
  await key('Enter',13,2)
  assert.ok(await copied())
})
await test('context menu follows right-click and clamps inside viewport',async()=>{
  const openAt = async (selector) => {
    const pt = await read(`(()=>{const e=${find(selector)};e.scrollIntoView({block:"nearest"});const r=e.getBoundingClientRect();return {x:Math.round(r.left+r.width/2),y:Math.round(r.top+r.height/2)}})()`)
    for (const type of ['mousePressed','mouseReleased'])
      await send('Input.dispatchMouseEvent', {type, x: pt.x, y: pt.y, button:'right', buttons: type==='mousePressed'?2:0, clickCount:1})
    await wait(200)
    const box = await read(`(()=>{const m=document.querySelector('.popup.more');if(!m)return null;const r=m.getBoundingClientRect();return {left:r.left,top:r.top,right:r.right,bottom:r.bottom,vw:window.innerWidth,vh:window.innerHeight}})()`)
    return {pt, box}
  }
  const {pt, box} = await openAt('#item-1')
  assert.ok(box, 'context menu should open')
  assert.ok(box.left >= 8 && box.top >= 8 && box.right <= box.vw - 8 && box.bottom <= box.vh - 8, 'menu stays inside viewport')
  assert.ok(Math.abs(box.left - pt.x) < 220 && Math.abs(box.top - pt.y) < 220, 'menu opens near cursor instead of pinned at bottom')
  await key('Escape',27)
  assert.ok(await read("!document.querySelector('.popup.more')"))
  await click('footer .trigger')
  const footerBox = await read(`(()=>{const m=document.querySelector('.popup.more'), f=document.querySelector('footer .trigger');return {mb:m.getBoundingClientRect().bottom, ft:f.getBoundingClientRect().top}})()`)
  assert.ok(footerBox.mb <= footerBox.ft + 4, 'footer more button keeps menu anchored above footer')
})
socket.close()
