const {chromium}=require('playwright-core'),fs=require('fs'),path=require('path'),assert=require('assert');
fs.mkdirSync('.tools',{recursive:true});
(async()=>{
 const browser=await chromium.launch({executablePath:'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',headless:true});
 try{
 const p=await browser.newPage({viewport:{width:996,height:648}});p.setDefaultTimeout(4500);
 const errors=[];p.on("pageerror",e=>errors.push(e.message))
 await p.route('http://localhost:19852/**',r=>{const v=new URL(r.request().url()).pathname,f=path.join('dist',v==='/'?'index.html':v);
 if(!fs.existsSync(f))return r.abort();return r.fulfill({path:f,contentType:{'.js':'text/javascript','.css':'text/css','.html':'text/html','.svg':'image/svg+xml'}[path.extname(f)]})});
 await p.addInitScript(()=>{
 const f={path:'C:\\Temp\\example.tmp',size:2000000,id:1,kind:'系统',label:'临时文件',mtime:1746000000,tip:'仅使用测试文件',routine:true,busy:false};
 const files=Array.from({length:73},(_,i)=>({path:['D:\\GameVideos\\旅行记录.mp4','C:\\Users\\Demo\\Downloads\\Windows.iso','D:\\备份\\照片.zip','D:\\SteamLibrary\\游戏资源.pak'][i]||'C:\\资料\\演示样例'+i+'.dat',size:Math.max(55,1600-i*24)*1048576,mtime:f.mtime}));
 window.__TAURI_INTERNALS__={invoke:async(cmd,args)=>{
 if(cmd==='atlas'){
 const {op,args:a}=args,G=2**30,now=Math.floor(Date.now()/1000)
 const current={id:1,path:'C:\\',parent:0,own:8*G,ownSize:8*G,count:874741,used:121*G,size:130*G}
 const items=['Users','Windows','Program Files','ProgramData','Program Files (x86)','Games','Tools','Downloads','Data','其他'].map((path,i)=>({...current,id:i+2,path:'C:\\'+path,parent:1,reason:i===0?"请进入后选择子文件夹":"",used:[43,24,15,9,8,5,4,2,1,1][i]*G}))
 const pathRows=files.slice(0,40).map((f,i)=>({...f,uid:String(i),chat:a.mode==='chat'?'微信':'',reason:i===3?'应用文件':'',kind:'视频'}))
 if(op==='status')return {service:true,serviceRunning:false,disks:window.built?['C:','D:'].map((disk,i)=>({disk,at:now,used:121*G,count:i?203741:874741,skipped:i?12:320})):[],errors:[],battery:false}
 if(op==='index'){window.calls=(window.calls||0)+1;window.built=true;return [{watching:true}]}
 if(op==='forget'){window.built=false;return}
 if(op==='tree')return {current,items,leaves:[],count:items.length,crumbs:[current]}
 if(op==='history')return {rows:[{name:'下载',delta:4111*2**20,kind:'目录'},{name:'Steam',delta:2164*2**20,kind:'软件'},{name:'视频',delta:763*2**20,kind:'目录'}],days:5,series:[]}
 if(op==='files'){
 const fast=a.mode==='large' && a.min>=50*2**20 && !window.offline;
 const sources=a.mode==='large'?a.disks.map(disk=>({disk,everything:fast,catalog:!!window.built})):null;
 if(!window.built&&!fast)return {count:0,bytes:0,items:[],sources};
 return {count:73,bytes:24*G,items:window.built?pathRows:pathRows.map(x=>({...x,reason:'仅可定位'})),sources}
 }
 if(op==='refreshLookup'){window.refreshed=true;return}
 if(op==='config')return null
 if(op==='records')return []
 if(op==='duplicates')return {count:1,bytes:G,skipped:0}
 if(op==='groups')return {count:1,groups:[pathRows.slice(0,2)]}
 if(op==='browse')return 'C:\\迁移测试'
 if(op==='preview')return {token:'demo',count:1,bytes:G,chat:a.mode==='chat',direct:a.target?G:0,target:a.target}
 if(op==='apps'||op==='categories')return [{name:'Steam',path:'D:\\SteamLibrary',used:G,source:'安装目录'}]
 throw Error(op)}
 if(cmd==='disks')return ['C:','D:'].map(id=>({id,label:id==='C:'?'Windows-SSD':'Data',total:(id==='C:'?150:326)*2**30,free:(id==='C:'?24:63)*2**30,system:id==='C:'}));
 if(cmd==='scan_files')return [1,{items:[f],limited:false,skipped:{'链接':1,'无权限':2}}];
 if(cmd==='inventory')return [];
 if(cmd==='analyze'){window.scope=args.disks.join(',');await new Promise(r=>setTimeout(r,600));if(window.cancelRequested){window.cancelRequested=false;throw '分析已取消'} return {files:files.filter(x=>args.disks.includes(x.path.slice(0,2))),checked:9999,elapsed:6000,inaccessible:3,skipped:14}}
 if(cmd==='cancel'){window.cancelRequested=true;return}
 if(cmd==='reveal'){window.opened=args.path;return}
 if(cmd==='progress')return {percent:0,text:'正在检查 C:\\　已查看 10000 个文件'};throw Error(cmd)}}
 });
 await p.goto('http://localhost:19852/');

 const b=name=>p.getByRole('button',{name,exact:true})
 const click=name=>b(name).first().click()
 const nav=name=>p.locator('aside .nav').filter({hasText:name}).click()
 const check=async (name,shot=false)=>{
 await p.waitForTimeout(130)
 let bad=await p.evaluate(()=>[...document.querySelectorAll('main,body,.filters,.fileInfo,.lookupHelp,.mapBottom,.atlasBar,.buildBar,.homeDrive,.quickLinks>button,aside,.row,.dashboard,.scroll.settings')].filter(e=>e.scrollWidth>e.clientWidth+3||(!e.classList.contains('scroll')&&(e.tagName==='MAIN'||e.tagName==='ASIDE')&&e.scrollHeight>e.clientHeight+4)).map(e=>[e.className||e.tagName,e.clientWidth,e.scrollWidth,e.clientHeight,e.scrollHeight]).slice(0,3))
 assert.deepStrictEqual(bad,[],name+" "+JSON.stringify(bad))
 if(shot)await p.screenshot({path:'.tools/v5'+name+'.png'})
 }
 await p.waitForSelector('.buildBar')
 await check('start',true)
 await nav('文件管理');await p.waitForSelector('.lookupSource')
 assert.equal(await p.locator('.lookupSource').innerText(),'Everything')
 assert(await p.locator('.atlasFile .icon').first().isDisabled())
 assert.equal(await p.evaluate(()=>window.calls||0),0)
 await check('everything',true)
 await p.setViewportSize({width:720,height:460})
 await check('everything720',true)
 await p.setViewportSize({width:996,height:648})
 await p.getByLabel('大小',{exact:true}).selectOption("10")
 await p.getByText('查找 50 MB 以下',{exact:false}).waitFor()
 assert.equal(await p.locator('.atlasFile').count(),0)
 await p.getByLabel('大小',{exact:true}).selectOption("100")
 await p.waitForSelector('.lookupSource')
 await nav('概览')
 await click('立即分析空间');await p.waitForSelector('.delta')
 await p.waitForTimeout(3450);await check('home',true)
 await nav('空间分析');await p.waitForSelector('.tile')
 await check('tree',true)
 await p.locator('.tile').first().click()
 await p.waitForSelector('.selectionBar')
 await p.locator('.tile').first().click({button:'right'})
 await p.waitForSelector('.actionMenu')
 assert(await p.locator('.actionMenu button').last().isDisabled())
 await check('menu',true)
 await p.keyboard.press("Escape")
 await p.evaluate(()=>{window.flashes=0;new MutationObserver(()=>{if(!document.querySelector(".tile"))window.flashes++}).observe(document.querySelector("main"),{subtree:true,childList:true})})
 for(let n=0;n<100;n++)await p.getByRole('button',{name:n%2?"占用空间":"文件大小",exact:true}).evaluate(el=>el.click())
 assert.equal(await p.evaluate(()=>window.flashes),0)
 for(let n=0;n<25;n++){await nav("恢复区");await nav("空间分析")}
 await p.waitForSelector('.selectionBar')
 assert.equal(await p.evaluate(()=>window.calls),1)
 await p.keyboard.press("Escape")
 console.log("100 toggles + 50 page changes passed")
 await click('目录详情');await p.keyboard.press('Escape')
 await click('软件');await p.waitForSelector('.appRow');await click('类型');await p.waitForSelector('.category');await click('变化');await click('空间地图')
 await nav('文件管理');await p.waitForSelector('.atlasFile')
 assert.equal(await p.locator('.lookupSource').innerText(),'Everything + 清风')
 await p.evaluate(()=>{window.offline=true})
 await p.getByTitle("刷新结果",{exact:true}).click()
 await p.waitForFunction(()=>window.refreshed && document.querySelector('.lookupSource')?.innerText==='清风')
 await p.evaluate(()=>{window.offline=false})
 await p.getByTitle("刷新结果",{exact:true}).click()
 await p.waitForFunction(()=>document.querySelector('.lookupSource')?.innerText==='Everything + 清风')
 await p.locator('.atlasFile .icon').first().click();await click('迁移');await p.waitForSelector('.drawer');await check('move',true);await p.keyboard.press('Escape')
 await click('重复文件');await click('开始比对');await p.waitForSelector('.duplicate');await click('保留最新')
 assert.equal(await p.locator('.duplicate .tick.yes').count(),1)
 await click('聊天附件');await p.locator('.atlasFile .icon').first().click();await click('暂存');await p.waitForSelector('.drawer');await check('chat',true);await p.keyboard.press('Escape')
 await nav('设置')
 await p.getByText('辅助服务已安装但没有运行',{exact:false}).waitFor()
 await click('卸载辅助服务')
 await p.getByText('这台电脑上所有账户',{exact:false}).waitFor()
 await click('取消')
 assert.equal(await b('确认卸载服务').count(),0)
 await click('深色');await click('薄荷绿');await check('dark',true)
 for(const [width,height] of [[720,460],[970,506],[996,648],[1216,810],[1920,1000]]){
 await p.setViewportSize({width,height})
 for(const name of ['概览','磁盘清理','文件管理','空间分析','恢复区','设置']){
 await nav(name)
 if(name==='文件管理'){await click('大文件');await check('list'+width,width===720||width===996);await click('快速查找');await check('quick'+width,width===720);await click('大文件')}
 await check(name+width,width===720)
 }
 if(width===720)await click('浅色')
 }
 assert.deepStrictEqual(errors,[]);console.log("UI checks finished")
 }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exit(1)})
