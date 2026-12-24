import assert from "node:assert/strict";
import {createServer} from "node:http";
import {readFile} from "node:fs/promises";

const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||"playwright");
const files=new Map(await Promise.all([
 ["/","index.html","text/html"],["/app.js","app.js","text/javascript"],["/style.css","style.css","text/css"],
 ["/tools.js","tools.js","text/javascript"],["/tools.css","tools.css","text/css"],
 ["/detached.html","detached.html","text/html"],["/detached.js","detached.js","text/javascript"],
 ["/resolution.js","resolution.js","text/javascript"]
].map(async ([route,name,type])=>[route,[await readFile(new URL("../ui/"+name,import.meta.url)),type]])));
const server=createServer((request,response)=>{
 const file=files.get(request.url);
 if(request.method!=="GET"||!file)return response.writeHead(404).end();
 response.writeHead(200,{"Content-Type":file[1]+"; charset=utf-8"}).end(file[0]);
});
await new Promise((resolve,reject)=>{server.once("error",reject);server.listen(0,"127.0.0.1",resolve);});
let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH});
 for(const viewport of [{width:1040,height:720},{width:650,height:540}]){
  for(const devMode of [true,false]){
    const context=await browser.newContext({viewport,deviceScaleFactor:1.5,serviceWorkers:"block"});
   const page=await context.newPage(),errors=[];
   page.on("pageerror",error=>errors.push(error.message));
   page.on("console",message=>{if(message.type()==="error")errors.push(message.text());});
   const origin="http://127.0.0.1:"+server.address().port;
   await context.route("**/*",route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
     await page.addInitScript(devMode=>{
       const physicalBounds=selector=>{
        const rect=document.querySelector(selector).getBoundingClientRect(),scale=window.devicePixelRatio;
        const x=Math.round(Math.max(0,rect.left)*scale),y=Math.round(Math.max(0,rect.top)*scale);
        return {x,y,width:Math.round(Math.min(innerWidth,rect.right)*scale)-x,height:Math.round(Math.min(innerHeight,rect.bottom)*scale)-y};
       };
       if(location.pathname==="/detached.html"){
       const calls=[],events=new Map(),status={name:"独立连接",ready:false,fullscreen:false,state:"connecting"};
       let desktopSize={width:800,height:600};
        Object.defineProperty(window,"fixture",{value:{calls,physicalBounds,fire:(name,payload)=>events.get(name)?.({payload}),setStatus:next=>Object.assign(status,next),config:()=>JSON.parse(localStorage.getItem("fixture-config"))}});
      window.__TAURI__={core:{invoke:async(command,args)=>{
       calls.push([command,structuredClone(args)]);
       switch(command){
         case "detached_status":return structuredClone(status);
         case "rdp_fullscreen":status.fullscreen=args.fullscreen;return status.fullscreen;
            case "rdp_reconnect":desktopSize=args.desktopSize??{width:args.bounds.width,height:args.bounds.height};return desktopSize;
           case "rdp_save_resolution":{
            const config=JSON.parse(localStorage.getItem("fixture-config"));
            Object.assign(config.profiles.find(profile=>profile.id==="sort-1"),args.desktopSize);
            localStorage.setItem("fixture-config",JSON.stringify(config));return;
           }
          case "rdp_desktop_size":return desktopSize;
         case "present_detached":case "reattach_embedded":case "rdp_cycle":return;
        default:throw new Error("Unexpected detached IPC command: "+command);
       }
      }},event:{listen:async(name,callback)=>{events.set(name,callback);return()=>events.delete(name);}}};
      return;
     }
    const baseProfile={port:3389,user:"test",domain:"",width:null,height:null,fullscreen:false,multimon:false,advanced:{},engine:"activex",group_id:null};
    const initial={profiles:[
     {...baseProfile,id:"profile-1",name:"现有连接",host:"203.0.113.11"},
     {...baseProfile,id:"profile-2",name:"第二连接",host:"203.0.113.12"}
      ],groups:[],ssh_profiles:{},default_id:"profile-1",default_width:1366,default_height:768,close_to_tray:true,minimize_to_tray:true,silent_start:false,view_mode:"list",open_shortcut:"Alt+Shift+R",panel_shortcut_enabled:true};
    const read=(key,fallback)=>JSON.parse(localStorage.getItem("fixture-"+key)??JSON.stringify(fallback));
    const write=(key,value)=>localStorage.setItem("fixture-"+key,JSON.stringify(value));
    let config=read("config",initial),workspace=read("workspace",{selected_group:"all",session_ids:[],active_session:null,show_sessions:false});
    let credentials=read("credentials",{}),sshCredentials=read("ssh-credentials",{}),autostart=read("autostart",false),visible=read("visible",true);
      const calls=[],events=new Map();
      let embeddedStatus="connected";
      let desktopSize={width:800,height:600};
      const updateProfile=(id,changes)=>{
       Object.assign(config.profiles.find(profile=>profile.id===id),changes);
       write("config",config);
      };
       Object.defineProperty(window,"fixture",{value:{calls,physicalBounds,fire:(name,payload)=>events.get(name)?.({payload}),updateProfile,setEmbeddedStatus:(status)=>{embeddedStatus=status;},config:()=>structuredClone(config),workspace:()=>structuredClone(workspace),credentials:()=>Object.keys(credentials),sshCredentials:()=>Object.keys(sshCredentials),prepareRestore:(next)=>{workspace=next;visible=false;write("workspace",workspace);write("visible",false);}}});
    window.__TAURI__={core:{invoke:async(command,args)=>{
     calls.push([command,structuredClone(args)]);
     switch(command){
      case "status":return {config:structuredClone(config),load_error:null,autostart,shortcuts:[config.open_shortcut,"Ctrl+Alt+F10"],platform_supported:true,tray_ready:true,dev_mode:devMode,saved_password_ids:Object.keys(credentials),saved_ssh_password_ids:Object.keys(sshCredentials),window_visible:visible,workspace:structuredClone(workspace)};
       case "save_config":
        config=structuredClone(args.config);write("config",config);
        for(const vault of [credentials,sshCredentials])for(const id of Object.keys(vault))if(!config.profiles.some(profile=>profile.id===id))delete vault[id];
        for(const credential of [args.credential,...(args.credentials??[])].filter(Boolean)){
         const vault=credential.kind==="ssh"?sshCredentials:credentials;
         if(credential.action==="set")vault[credential.id]=credential.password;
         if(credential.action==="remove")delete vault[credential.id];
        }
       write("credentials",credentials);write("ssh-credentials",sshCredentials);return structuredClone(config);
      case "save_workspace":workspace=structuredClone(args.workspace);write("workspace",workspace);return;
      case "set_autostart":autostart=args.enabled;write("autostart",autostart);return autostart;
        case "connect_embedded":return args.profile.id;
           case "rdp_reconnect":desktopSize=args.desktopSize??{width:args.bounds.width,height:args.bounds.height};return desktopSize;
          case "rdp_save_resolution":updateProfile(args.id,args.desktopSize);return;
         case "rdp_desktop_size":return desktopSize;
       case "rdp_fullscreen":return args.fullscreen;
       case "detach_embedded":case "reattach_embedded":return;
       case "embedded_status":return embeddedStatus;
       case "rdp_sync_status":return {registered:true,enabled:true,running:false,auto_sync:true,manager_auto_sync:true,last_synced_at:null,error_code:null};
       case "rdp_sync_now":return;
       case "open_ssh":case "open_mstsc":case "present_embedded":case "disconnect_embedded":case "hide":case "window_action":return;
      default:throw new Error("Unexpected IPC command: "+command);
     }
    }},event:{listen:async(name,callback)=>{events.set(name,callback);return()=>events.delete(name);}}};
   },devMode);
   const waitForCall=async(command,count=1)=>page.waitForFunction(({command,count})=>window.fixture.calls.filter(call=>call[0]===command).length>=count,{command,count});
     const calls=async(command)=>page.evaluate(command=>window.fixture.calls.filter(call=>call[0]===command).map(call=>call[1]),command);
      const physicalBounds=selector=>page.evaluate(selector=>window.fixture.physicalBounds(selector),selector);
      const waitForFullscreenOverlay=command=>page.waitForFunction(command=>{
       const overlay=window.fixture.calls.filter(([name])=>name===command).at(-1)?.[1].overlay;
       const expected=window.fixture.physicalBounds("#fullscreen-controls");
       return !document.getElementById("fullscreen-menu").hidden && overlay &&
        overlay.x===expected.x && overlay.y===expected.y &&
        overlay.width===expected.width && overlay.height===expected.height;
      },command);
      const chooseResolution=async(trigger,value)=>{
       await page.locator(trigger).click();
       await page.locator("#rdp-resolution-dialog").waitFor({state:"visible"});
       const options=page.locator("#rdp-resolution-options");
       if(await options.evaluate(element=>element.tagName)==="SELECT")await options.selectOption(value);
       else await options.locator(`[value="${value}"], [data-value="${value}"]`).click();
      };
       const checkResolutionChange=async({trigger,value,desktopSize,surface,label,id,profileId=id})=>{
        const previousCalls=(await calls("rdp_reconnect")).length;
        const previousSaves=(await calls("rdp_save_resolution")).length;
        await chooseResolution(trigger,value);
        await waitForCall("rdp_reconnect",previousCalls+1);
        await waitForCall("rdp_save_resolution",previousSaves+1);
       await page.locator("#rdp-resolution-dialog").waitFor({state:"hidden"});
       const reconnects=await calls("rdp_reconnect"),last=reconnects.at(-1);
       assert.equal(reconnects.length,previousCalls+1,"choosing a resolution reconnects exactly once");
        assert.deepEqual(last,{...(id?{id}:{}),bounds:await physicalBounds(surface),desktopSize});
        const saves=await calls("rdp_save_resolution");
        assert.equal(saves.length,previousSaves+1,"choosing a resolution saves exactly once");
        assert.deepEqual(saves.at(-1),{...(id?{id}:{}),desktopSize});
        const profile=await page.evaluate(id=>window.fixture.config().profiles.find(profile=>profile.id===id),profileId);
        assert.deepEqual({width:profile.width,height:profile.height},desktopSize,"manual resolution updates the target profile");
       assert.notDeepEqual(desktopSize,{width:last.bounds.width,height:last.bounds.height},"desktop size is independent of physical bounds");
       await page.waitForFunction(({label,desktopSize})=>document.querySelector(label).textContent===`${desktopSize.width} × ${desktopSize.height}`,{label,desktopSize});
      };
    const checkOverflow=async()=>assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth),viewport.width,"horizontal overflow");
     const editProfile=async(name)=>page.locator(".profile").filter({hasText:name}).getByRole("button",{name:"编辑"}).click();
     const editorField=name=>page.locator(`#editor [name="${name}"]`);
     const openSshEditor=async()=>{
      const summaries=editorField("ssh_port").locator('xpath=ancestor::details[not(@open)]/summary');
      while(await summaries.count())await summaries.first().click();
     };
     const setEditorValue=async(name,value)=>{
      const field=editorField(name);
      if(await field.evaluate(element=>element.tagName)==="SELECT")await field.selectOption(value);
      else await field.fill(value);
     };
     const checkEditorDefaults=async(colorDepth)=>{
      for(const [name,checked] of [["redirect_clipboard",true],["redirect_drives",true],["redirect_printers",false],["redirect_smart_cards",false]])
       assert.equal(await editorField(name).isChecked(),checked,`${name} default`);
      assert.equal(await editorField("scale_percent").inputValue(),"100");
      assert.equal(await editorField("color_depth").inputValue(),String(colorDepth));
      assert.equal(await editorField("width").inputValue(),"");
      assert.equal(await editorField("height").inputValue(),"");
      await openSshEditor();
      for(const [name,value] of [["ssh_port","22"],["ssh_username",""],["ssh_identity_file",""],["ssh_certificate_file",""],["ssh_password",""]])
       assert.equal(await editorField(name).inputValue(),value,`${name} default`);
      await checkOverflow();
     };
    const checkIconButton=async(button,label)=>{
     assert.equal(await button.getAttribute("aria-label"),label);
     assert.equal(await button.locator('svg[aria-hidden="true"]').count(),1,`${label} must contain an accessible decorative icon`);
     assert.equal(await button.evaluate(element=>{
      const copy=element.cloneNode(true);
      copy.querySelectorAll('[aria-hidden="true"], svg').forEach(icon=>icon.remove());
      return copy.textContent.trim();
     }),"",`${label} must display only an icon`);
    };
    const settingsPanels=["startup","window","shortcuts"];
    const settingsTab=name=>page.locator(`#settings-tab-${name}[role=tab][aria-controls="settings-panel-${name}"]`);
    const checkSettingsPanel=async(selected)=>{
     for(const name of settingsPanels){
      assert.equal(await settingsTab(name).getAttribute("aria-selected"),String(name===selected),`${name} selection`);
      assert.equal(await settingsTab(name).getAttribute("tabindex"),name===selected?"0":"-1",`${name} keyboard tab stop`);
      assert.equal(await page.locator(`#settings-panel-${name}[role=tabpanel][aria-labelledby="settings-tab-${name}"]`).isVisible(),name===selected,`${name} visibility`);
     }
     await checkOverflow();
    };
    const pressSettingsKey=async(from,key,to)=>{
     await settingsTab(from).press(key);
     await checkSettingsPanel(to);
     assert.equal(await settingsTab(to).evaluate(element=>element===document.activeElement),true,`${key} moves focus to ${to}`);
    };
   await page.goto(origin);
    await page.locator("#profiles").getByText("现有连接",{exact:true}).waitFor();
    await page.waitForFunction(()=>document.getElementById("sync-status").textContent==="尚未同步");
    assert.equal(await page.locator("#sync-status").getAttribute("title"),"自动同步已启用");
    await page.locator("#sync-now").click();
    await waitForCall("rdp_sync_now");
    await page.waitForFunction(()=>!document.getElementById("sync-now").disabled);
    assert.equal(await page.evaluate(()=>!document.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true}))),true,"main view suppresses the context menu");
   assert.equal(await page.locator("#devtools").isVisible(),devMode);
   assert.equal(await page.locator("#shortcut-label").textContent(),"Alt + Shift + R");
    assert.equal(await page.locator("[name=engine], #rdpc-path, #save-path").count(),0);
    for(const [id,label] of [["settings-open","设置"],["hide","隐藏到托盘"],["minimize","最小化"],["maximize","最大化或还原"],["close","关闭"],["group-new","新建分组"]])await checkIconButton(page.locator("#"+id),label);
    if(devMode)await checkIconButton(page.locator("#devtools"),"开发者工具");
    const firstCard=page.locator(".profile").filter({hasText:"现有连接"});
     for(const label of ["连接 现有连接","使用 MSTSC 打开 现有连接","SSH 连接 现有连接","编辑 现有连接"])await checkIconButton(firstCard.getByRole("button",{name:label,exact:true}),label);
     await firstCard.getByRole("button",{name:"SSH 连接 现有连接",exact:true}).click();
     await waitForCall("open_ssh");
     assert.deepEqual((await calls("open_ssh"))[0],{id:"profile-1"});
    await firstCard.getByRole("button",{name:"使用 MSTSC 打开 现有连接",exact:true}).click();
    await waitForCall("open_mstsc");
     assert.deepEqual((await calls("open_mstsc"))[0],{profile:await page.evaluate(()=>window.fixture.config().profiles[0])});
     assert.match(await page.locator("#status").textContent(),/核对目标后勾选剪贴板和本地磁盘/);
     const mstscError="MSTSC TLS 握手失败。请检查服务器证书。";
     await page.evaluate(message=>window.fixture.fire("rdp-mstsc-error",message),mstscError);
     assert.equal(await page.locator("#status").textContent(),mstscError);
     assert.equal(await page.locator("#status").getAttribute("data-tone"),"error");
    assert.equal((await calls("connect_embedded")).length,0);
   await checkOverflow();

    if (viewport.width === 1040 && devMode) {
     await editProfile("现有连接");
     const saveCount=(await calls("save_config")).length;
     await page.evaluate(async()=>{
      window.fixture.updateProfile("profile-1",{port:3391});
      await window.fixture.fire("rdp-config-updated");
     });
     await page.locator("#save").click();
     assert.match(await page.locator("#status").textContent(),/此连接已更新/);
     assert.equal((await calls("save_config")).length,saveCount);
     await page.locator('[data-close="editor-dialog"]').click();
     await page.evaluate(async()=>{
      window.fixture.updateProfile("profile-1",{port:3389});
      await window.fixture.fire("rdp-config-updated");
     });
    }

    // Connecting a new profile with a one-time password must not save either.
    await page.locator("#new").click();
    await checkEditorDefaults(16);
   await page.locator("[name=name]").fill("临时连接");
   await page.locator("[name=host]").fill("203.0.113.99");
   await page.locator("[name=password]").fill("one-time-placeholder");
   await page.locator("#connect").click();
   await waitForCall("connect_embedded");
   await page.waitForFunction(()=>document.getElementById("session-status").textContent==="已连接");
   const first=(await calls("connect_embedded"))[0];
   assert.equal(first.profile.host,"203.0.113.99");
    assert.equal(first.profile.engine,"activex");
    assert.deepEqual({width:first.profile.width,height:first.profile.height},{width:null,height:null},"inherited resolution remains nullable in the UI IPC payload");
    for(const [name,value] of Object.entries({redirect_clipboard:true,redirect_drives:true,redirect_printers:false,redirect_smart_cards:false,scale_percent:100,color_depth:16}))
     assert.equal(first.profile.advanced[name],value,`${name} default reaches IPC`);
   assert.equal(first.password,"one-time-placeholder");
   assert.equal(first.savedOnly,undefined);
   assert.ok(first.bounds.width>0&&first.bounds.height>0&&first.bounds.x>=0&&first.bounds.y>=0);
   await page.waitForFunction(()=>window.fixture.calls.some(([command,args])=>command==="present_embedded"&&args.id));
   const expectedBounds=await page.locator("#embedded-surface").evaluate(element=>{
    const rect=element.getBoundingClientRect(),scale=window.devicePixelRatio;
    const left=Math.max(0,rect.left),top=Math.max(0,rect.top);
    const right=Math.min(window.innerWidth,rect.right),bottom=Math.min(window.innerHeight,rect.bottom);
     const x=Math.round(left*scale),y=Math.round(top*scale);
     return {x,y,width:Math.round(right*scale)-x,height:Math.round(bottom*scale)-y};
   });
   assert.deepEqual(first.bounds,expectedBounds);
   assert.deepEqual((await calls("present_embedded")).find(args=>args.id===first.profile.id).bounds,expectedBounds);
   assert.equal(await page.locator("[name=password]").inputValue(),"");
   assert.ok(!(await page.evaluate(()=>JSON.stringify(window.fixture.config()))).includes("one-time-placeholder"));
   assert.ok(!(await page.evaluate(()=>JSON.stringify(window.fixture.calls.filter(([command])=>command==="save_config"||command==="save_workspace")))).includes("one-time-placeholder"));
   assert.ok(!(await page.evaluate(()=>JSON.stringify(localStorage))).includes("one-time-placeholder"));
    assert.ok(!(await page.evaluate(()=>window.fixture.workspace().session_ids)).includes(first.profile.id));
    await page.locator("#session-open-mstsc").click();
    await waitForCall("open_mstsc",2);
    assert.deepEqual((await calls("open_mstsc"))[1],{profile:first.profile});
    assert.equal(await page.locator('#session-list .session-list-item[aria-current="true"] strong').textContent(),"临时连接");
    await checkOverflow();
   await page.locator("#back-connections").click();
   await page.locator("#connections-view").waitFor({state:"visible"});
    assert.ok((await calls("present_embedded")).some(args=>args.id===null&&args.bounds===null));
    await page.locator("#sessions-return").click();
    await page.waitForFunction(id=>window.fixture.calls.filter(([command])=>command==="present_embedded").at(-1)?.[1].id===id,first.profile.id);
    const presentationCount=(await calls("present_embedded")).length;
    await page.evaluate(()=>window.fixture.setEmbeddedStatus("disconnected"));
    await page.waitForFunction(count=>{
     const presentations=window.fixture.calls.filter(([command])=>command==="present_embedded");
     return presentations.length>count&&presentations.at(-1)[1].id===null&&presentations.at(-1)[1].bounds===null;
    },presentationCount);
    assert.equal(await page.locator("#session-status").textContent(),"已断开");
    assert.equal(await page.locator("#embedded-message").isVisible(),true);
    assert.equal(await page.locator("#embedded-message").textContent(),"远程桌面连接已断开。");
    await page.locator("#disconnect-session").click();
   await waitForCall("disconnect_embedded");
    assert.equal((await calls("disconnect_embedded"))[0].id,first.profile.id);
    await page.locator("#connections-view").waitFor({state:"visible"});
    await page.locator("#sessions-return").click();
    await page.locator("#session-view").waitFor({state:"visible"});
    assert.equal(await page.locator("#session-list .session-tab-close").count(),0);
    assert.equal(await page.locator("#session-list .session-list-item").filter({hasText:"现有连接"}).locator("small").first().textContent(),"待连接");
    await page.locator("#back-connections").click();
    await page.locator("#connections-view").waitFor({state:"visible"});

    await page.locator("#group-new").click();
   await page.locator("#group-name").fill("工作");
   await page.locator("#group-form").getByRole("button",{name:"保存"}).click();
   await page.locator("#group-dialog").waitFor({state:"hidden"});
   const group=(await page.evaluate(()=>window.fixture.config())).groups[0];
    assert.equal(group.name,"工作");
    assert.ok(group.id);
    for(const label of ["重命名分组 工作","删除分组 工作"])await checkIconButton(page.getByRole("button",{name:label,exact:true}),label);
    await editProfile("现有连接");
    await checkEditorDefaults(32);
    await page.locator("[name=group_id]").selectOption(group.id);
    await editorField("redirect_clipboard").uncheck();
    await editorField("redirect_drives").uncheck();
    await editorField("redirect_printers").check();
    await editorField("redirect_smart_cards").check();
    await setEditorValue("scale_percent","125");
    await setEditorValue("color_depth","16");
    await editorField("width").fill("1920");
    await editorField("height").fill("1080");
    await page.locator("[name=password]").fill("saved-placeholder");
    const connectionsBeforeSave=(await calls("connect_embedded")).length;
    await page.locator("#save-connect").click();
    await page.locator("#editor-dialog").waitFor({state:"hidden"});
    await waitForCall("connect_embedded",connectionsBeforeSave+1);
    const savedConnection=(await calls("connect_embedded")).at(-1);
    assert.equal(savedConnection.profile.id,"profile-1");
    assert.equal(savedConnection.profile.user,"test");
    assert.ok(!Object.hasOwn(savedConnection,"password"),"the native client reads the saved credential");
    assert.equal(await editorField("password").inputValue(),"");
   const saved=(await calls("save_config")).find(args=>args.credential);
   assert.deepEqual(saved.credential,{action:"set",id:"profile-1",password:"saved-placeholder"});
   assert.ok(!JSON.stringify(saved.config).includes("saved-placeholder"));
   assert.deepEqual(await page.evaluate(()=>window.fixture.credentials()),["profile-1"]);
    assert.equal((await page.evaluate(()=>window.fixture.config())).profiles.find(profile=>profile.id==="profile-1").group_id,group.id);
    const profileSettings=await page.evaluate(()=>window.fixture.config().profiles.find(profile=>profile.id==="profile-1"));
    assert.deepEqual({width:profileSettings.width,height:profileSettings.height},{width:1920,height:1080});
     for(const [name,value] of Object.entries({redirect_clipboard:false,redirect_drives:false,redirect_printers:true,redirect_smart_cards:true,scale_percent:125,color_depth:16}))
      assert.equal(profileSettings.advanced[name],value,`${name} persisted`);
     await page.locator("#disconnect-session").click();
     await page.locator("#connections-view").waitFor({state:"visible"});
     await editProfile("现有连接");
    await openSshEditor();
    assert.equal(await page.locator("#forget-ssh-credential-label").isVisible(),false,"RDP credential must not imply an SSH credential");
    for(const [name,value] of [["ssh_port","2222"],["ssh_username","ssh-user"],["ssh_identity_file","C:\\keys\\id_ed25519"],["ssh_certificate_file","C:\\keys\\id_ed25519-cert.pub"],["ssh_password","ssh-fixture-placeholder"]])
     await editorField(name).fill(value);
    await page.locator("#save").click();
    await page.locator("#editor-dialog").waitFor({state:"hidden"});
    const sshSave=(await calls("save_config")).at(-1);
    assert.deepEqual(sshSave.credentials,[{kind:"ssh",action:"set",id:"profile-1",password:"ssh-fixture-placeholder"}]);
    assert.equal(sshSave.credential,undefined,"SSH save must not modify the RDP credential");
    assert.deepEqual(sshSave.config.ssh_profiles["profile-1"],{port:2222,username:"ssh-user",identity_file:"C:\\keys\\id_ed25519",certificate_file:"C:\\keys\\id_ed25519-cert.pub"});
    assert.ok(!JSON.stringify(sshSave.config).includes("ssh-fixture-placeholder"));
    assert.deepEqual(await page.evaluate(()=>window.fixture.credentials()),["profile-1"]);
    assert.deepEqual(await page.evaluate(()=>window.fixture.sshCredentials()),["profile-1"]);
    assert.ok(!(await page.evaluate(()=>Object.entries(localStorage).filter(([key])=>key!=="fixture-ssh-credentials").map(([,value])=>value).join("\n"))).includes("ssh-fixture-placeholder"),"SSH secret must stay in the mock vault");
    const [sshDownload]=await Promise.all([page.waitForEvent("download"),page.locator("#export-connections").click()]);
    const sshExportChunks=[];
    for await(const chunk of await sshDownload.createReadStream())sshExportChunks.push(chunk);
    assert.ok(!Buffer.concat(sshExportChunks).toString("utf8").includes("ssh-fixture-placeholder"),"export must exclude the SSH credential");
   await page.locator("#groups .group-button").filter({hasText:"工作"}).click();
   assert.equal(await page.locator(".profile").count(),1);
   await page.locator("#view-grid").click();
   await page.waitForFunction(()=>window.fixture.config().view_mode==="grid");
   assert.equal(await page.locator("#view-grid").getAttribute("aria-pressed"),"true");
   await checkOverflow();

     await page.locator("#settings-open").click();
     const resolutionPanel=await page.locator("#default-width").evaluate(element=>element.closest('[role="tabpanel"]').id);
     await page.locator(`#${resolutionPanel.replace("panel","tab")}`).click();
     assert.equal(await page.locator("#default-width").inputValue(),"1366");
     assert.equal(await page.locator("#default-height").inputValue(),"768");
     await page.locator("#default-width").fill("1600");
     await page.locator("#default-height").fill("900");
     await page.locator("#save-default-resolution").click();
     await page.waitForFunction(()=>window.fixture.config().default_width===1600&&window.fixture.config().default_height===900);
    for(const [name,controls] of [["startup",["autostart","silent-start"]],["window",["close-to-tray","minimize-to-tray"]],["shortcuts",["open-shortcut"]]]){
     for(const control of controls)assert.equal(await page.locator(`#settings-panel-${name} #${control}`).count(),1,`${control} belongs to ${name}`);
    }
    await settingsTab("startup").click();
    await checkSettingsPanel("startup");
    await pressSettingsKey("startup","ArrowRight","window");
    await pressSettingsKey("window","ArrowRight","shortcuts");
    await pressSettingsKey("shortcuts","ArrowRight","startup");
    await pressSettingsKey("startup","ArrowLeft","shortcuts");
    await pressSettingsKey("shortcuts","Home","startup");
    await pressSettingsKey("startup","End","shortcuts");
    await settingsTab("startup").click();
    await page.locator("#autostart").check();
   await waitForCall("set_autostart");
   assert.equal((await calls("set_autostart"))[0].enabled,true);
    await page.locator("#silent-start").check();
    await page.waitForFunction(()=>window.fixture.config().silent_start===true);
    await settingsTab("window").click();
    await checkSettingsPanel("window");
   await page.locator("#close-to-tray").uncheck();
   await page.waitForFunction(()=>window.fixture.config().close_to_tray===false);
    await page.locator("#minimize-to-tray").uncheck();
    await page.waitForFunction(()=>window.fixture.config().minimize_to_tray===false);
     await settingsTab("shortcuts").click();
     await checkSettingsPanel("shortcuts");
    await page.locator("#panel-shortcut-enabled").uncheck();
    await page.waitForFunction(()=>window.fixture.config().panel_shortcut_enabled===false);
    assert.equal(await page.locator("#open-shortcut").isDisabled(),true);
    assert.equal(await page.locator("#save-shortcut").isDisabled(),true);
    assert.equal(await page.locator("#shortcut-label").textContent(),"已停用");
    await page.locator("#panel-shortcut-enabled").check();
    await page.waitForFunction(()=>window.fixture.config().panel_shortcut_enabled===true);
   await page.locator("#open-shortcut").focus();
   await page.locator("#open-shortcut").press("Control+Shift+K");
   await page.locator("#save-shortcut").click();
   await page.waitForFunction(()=>window.fixture.config().open_shortcut==="Ctrl+Shift+K");
   await page.locator('#settings-dialog [data-close="settings-dialog"]').click();

   // Restore both tabs while hidden. Only the tab with a saved credential may reconnect.
   await page.waitForFunction(groupId=>window.fixture.workspace().selected_group===groupId,group.id);
   await page.evaluate(groupId=>window.fixture.prepareRestore({selected_group:groupId,session_ids:["profile-1","profile-2"],active_session:"profile-2",show_sessions:true}),group.id);
   await page.reload();
   await page.locator("#session-view").waitFor({state:"visible"});
   assert.deepEqual(await page.locator("#session-list .session-list-item strong").allTextContents(),["现有连接","第二连接"]);
   assert.equal(await page.locator("#session-list .session-list-item").filter({hasText:"第二连接"}).getAttribute("aria-current"),"true");
   await page.waitForTimeout(250);
   assert.equal((await calls("connect_embedded")).length,0,"hidden window must not reconnect");
   await page.evaluate(()=>window.fixture.fire("rdp-window-shown"));
   await waitForCall("connect_embedded");
   await page.waitForFunction(()=>document.getElementById("session-status").textContent==="未连接");
   await page.waitForTimeout(250);
   const restored=await calls("connect_embedded");
   assert.equal(restored.length,1,"profile without saved credential must not reconnect");
     assert.equal(restored[0].profile.id,"profile-1");
     assert.deepEqual({width:restored[0].profile.width,height:restored[0].profile.height},{width:1920,height:1080});
     for(const [name,value] of Object.entries({redirect_clipboard:false,redirect_drives:false,redirect_printers:true,redirect_smart_cards:true,scale_percent:125,color_depth:16}))
      assert.equal(restored[0].profile.advanced[name],value,`${name} reaches restored connection`);
    assert.equal(restored[0].savedOnly,true);
    assert.ok(!Object.hasOwn(restored[0],"password"));
    const sessionItem=name=>page.locator("#session-list .session-list-item").filter({hasText:name});
    await sessionItem("现有连接").locator(".session-dot.online").waitFor();
    assert.equal(await sessionItem("第二连接").locator(".session-dot.offline").count(),1);
     assert.deepEqual(await page.locator("#session-list .session-group-name").allTextContents(),["工作","未分组"]);
     assert.equal(await sessionItem("现有连接").locator("xpath=ancestor::section[contains(@class,'session-group')]").locator(".session-group-name").textContent(),"工作");
     assert.equal(await sessionItem("第二连接").locator("xpath=ancestor::section[contains(@class,'session-group')]").locator(".session-group-name").textContent(),"未分组");
     const workGroup=page.locator("#session-list .session-list-heading").filter({hasText:"工作"});
     await workGroup.click();
     assert.equal(await workGroup.getAttribute("aria-expanded"),"false");
     assert.equal(await sessionItem("现有连接").isVisible(),false);
     await workGroup.click();
     assert.equal(await sessionItem("现有连接").isVisible(),true);
     assert.equal(await sessionItem("第二连接").locator("small").first().textContent(),"待连接");
    await page.locator("#session-search").fill("第二");
    assert.equal(await sessionItem("现有连接").count(),0);
    assert.equal(await sessionItem("第二连接").count(),1);
    await page.locator("#session-search").fill("");
    await sessionItem("第二连接").click();
    await waitForCall("connect_embedded",2);
    await sessionItem("第二连接").locator(".session-dot.online").waitFor();
    assert.equal(await page.locator("#session-list .session-list-item").filter({hasText:"第二连接"}).getAttribute("aria-current"),"true");
    const connectionCount=(await calls("connect_embedded")).length;
    const disconnectionCount=(await calls("disconnect_embedded")).length;
     await sessionItem("现有连接").click();
     assert.equal(await page.locator("#session-list .session-list-item").filter({hasText:"现有连接"}).getAttribute("aria-current"),"true");
     await page.keyboard.press("Alt+ArrowRight");
     await page.waitForFunction(()=>document.querySelector('#session-list .session-list-item[aria-current="true"] strong').textContent.includes("第二连接"));
     await page.keyboard.press("Alt+ArrowLeft");
     await page.waitForFunction(()=>document.querySelector('#session-list .session-list-item[aria-current="true"] strong').textContent.includes("现有连接"));
     await page.evaluate(()=>window.fixture.fire("rdp-cycle-session",1));
     await page.waitForFunction(()=>document.querySelector('#session-list .session-list-item[aria-current="true"] strong').textContent.includes("第二连接"));
     await page.evaluate(()=>window.fixture.fire("rdp-cycle-session",-1));
     await page.waitForFunction(()=>document.querySelector('#session-list .session-list-item[aria-current="true"] strong').textContent.includes("现有连接"));
     await page.waitForFunction(()=>window.fixture.calls.filter(([command])=>command==="present_embedded").at(-1)?.[1].id==="profile-1");
     const profileResolution=await page.evaluate(()=>{
      const {width,height}=window.fixture.config().profiles.find(profile=>profile.id==="profile-1");
      return {width,height};
     });
      const configSaveCount=(await calls("save_config")).length;
      const resolutionSaveCount=(await calls("rdp_save_resolution")).length;
     const beforeResize=await physicalBounds("#embedded-surface");
     await page.setViewportSize({width:viewport.width-40,height:viewport.height-35});
     const resizedBounds=await physicalBounds("#embedded-surface");
     assert.notDeepEqual(resizedBounds,beforeResize,"resize must change the embedded physical viewport");
     await page.locator("#reconnect-session").click();
     await waitForCall("rdp_reconnect");
     await page.waitForFunction(()=>!document.getElementById("reconnect-session").disabled);
      assert.deepEqual((await calls("rdp_reconnect")).at(-1),{id:"profile-1",bounds:resizedBounds});
      await page.waitForFunction(size=>document.getElementById("session-resolution").textContent===`${size.width} × ${size.height}`,resizedBounds);
     assert.deepEqual(await page.evaluate(()=>{
      const {width,height}=window.fixture.config().profiles.find(profile=>profile.id==="profile-1");
      return {width,height};
     }),profileResolution,"reconnect must not change the saved resolution");
      assert.equal((await calls("save_config")).length,configSaveCount,"reconnect must not save profile settings");
      assert.equal((await calls("rdp_save_resolution")).length,resolutionSaveCount,"viewport reconnect must not persist resolution");
     assert.equal((await calls("connect_embedded")).length,connectionCount,"live reconnect must not create a new control");
     assert.equal((await calls("disconnect_embedded")).length,disconnectionCount,"live reconnect must not destroy the control");
     await page.setViewportSize(viewport);
      const normalBounds=await physicalBounds("#embedded-surface");
      const reconnectBeforeFullscreen=(await calls("rdp_reconnect")).length;
    await page.locator("#fullscreen-session").click();
    await page.waitForFunction(()=>document.body.classList.contains("session-fullscreen"));
    assert.deepEqual((await calls("rdp_fullscreen")).at(-1),{fullscreen:true});
    assert.equal(await page.locator(".session-sidebar").isVisible(),false);
    assert.equal(await page.locator(".titlebar").isVisible(),false);
    assert.equal(await page.locator("#fullscreen-session").getAttribute("aria-pressed"),"true");
     assert.equal(await page.locator(".session-toolbar").isVisible(),false);
     const fullscreenBounds={x:0,y:0,width:Math.round(viewport.width*1.5),height:Math.round(viewport.height*1.5)};
     assert.deepEqual(await physicalBounds("#embedded-surface"),fullscreenBounds);
    await page.waitForFunction(()=>{
     const rect=document.getElementById("embedded-surface").getBoundingClientRect(),scale=window.devicePixelRatio;
     const x=Math.round(Math.max(0,rect.left)*scale),y=Math.round(Math.max(0,rect.top)*scale);
     const expected={x,y,width:Math.round(Math.min(innerWidth,rect.right)*scale)-x,height:Math.round(Math.min(innerHeight,rect.bottom)*scale)-y};
     const last=window.fixture.calls.filter(([command])=>command==="present_embedded").at(-1)?.[1];
     return last?.id==="profile-1"&&JSON.stringify(last.bounds)===JSON.stringify(expected);
     });
     await waitForCall("rdp_reconnect",reconnectBeforeFullscreen+1);
      assert.deepEqual((await calls("rdp_reconnect")).at(-1),{id:"profile-1",bounds:fullscreenBounds});
      assert.equal((await calls("rdp_save_resolution")).length,resolutionSaveCount,"automatic fullscreen fit must not persist resolution");
     assert.ok(Math.abs(fullscreenBounds.width/fullscreenBounds.height-viewport.width/viewport.height)<0.002,"fullscreen reconnect keeps the viewport ratio");
     await page.locator("#fullscreen-menu-toggle").click();
     assert.equal(await page.locator("#fullscreen-menu").isVisible(),true);
      await waitForFullscreenOverlay("present_embedded");
      if(viewport.width===1040&&devMode){
       await checkResolutionChange({trigger:"#fullscreen-resolution-picker",value:"1920x1080",desktopSize:{width:1920,height:1080},surface:"#embedded-surface",label:"#fullscreen-resolution",id:"profile-1"});
       assert.equal(await page.locator("body.session-fullscreen").count(),1);
       if(!await page.locator("#fullscreen-menu").isVisible())await page.locator("#fullscreen-menu-toggle").click();
      }
      await page.keyboard.press("Escape");
     assert.equal(await page.locator("#fullscreen-menu").isVisible(),false);
     assert.equal(await page.locator("#fullscreen-menu-toggle").isVisible(),true);
     await page.locator("#fullscreen-menu-toggle").click();
     await page.locator("#fullscreen-next").click();
     await page.waitForFunction(()=>document.querySelector('#session-list .session-list-item[aria-current="true"] strong').textContent.includes("第二连接"));
     await page.locator("#fullscreen-menu-toggle").click();
     await page.locator("#fullscreen-previous").click();
     await page.waitForFunction(()=>document.querySelector('#session-list .session-list-item[aria-current="true"] strong').textContent.includes("现有连接"));
     await page.waitForFunction(()=>document.getElementById("session-status").textContent==="已连接");
      const reconnectBeforeExit=(await calls("rdp_reconnect")).length;
      const resolutionSavesBeforeExit=(await calls("rdp_save_resolution")).length;
     await page.locator("#fullscreen-menu-toggle").click();
     await page.locator("#fullscreen-exit").click();
     await page.waitForFunction(()=>!document.body.classList.contains("session-fullscreen"));
     assert.deepEqual((await calls("rdp_fullscreen")).at(-1),{fullscreen:false});
     assert.equal(await page.locator(".session-sidebar").isVisible(),true);
      await waitForCall("rdp_reconnect",reconnectBeforeExit+1);
       assert.deepEqual((await calls("rdp_reconnect")).at(-1),{id:"profile-1",bounds:normalBounds});
       assert.equal((await calls("rdp_save_resolution")).length,resolutionSavesBeforeExit,"automatic fullscreen exit fit must not persist resolution");
      await page.waitForFunction(()=>document.getElementById("session-status").textContent==="已连接");
       const configBeforeResolution=await page.evaluate(()=>window.fixture.config());
       const savesBeforeResolution=(await calls("save_config")).length;
       if(viewport.width===1040&&devMode){
        const savesBeforeManualFit=(await calls("rdp_save_resolution")).length;
        await chooseResolution("#session-resolution-picker","fit");
        await waitForCall("rdp_save_resolution",savesBeforeManualFit+1);
        const fitRequest=(await calls("rdp_reconnect")).at(-1);
        assert.equal(Object.hasOwn(fitRequest,"desktopSize"),false);
        assert.deepEqual((await calls("rdp_save_resolution")).at(-1),{
         id:"profile-1",desktopSize:{width:fitRequest.bounds.width,height:fitRequest.bounds.height},
        },"picker fit saves the requested viewport size");
       }
       await checkResolutionChange({trigger:"#session-resolution-picker",value:"1920x1080",desktopSize:{width:1920,height:1080},surface:"#embedded-surface",label:"#session-resolution",id:"profile-1"});
       const reconnectBeforeCustom=(await calls("rdp_reconnect")).length;
       const savesBeforeCustom=(await calls("rdp_save_resolution")).length;
      await chooseResolution("#session-resolution-picker","custom");
      await page.locator("#rdp-resolution-width").fill("0");
      await page.locator("#rdp-resolution-height").fill("900");
      if(await page.locator("#rdp-resolution-apply").isEnabled())await page.locator("#rdp-resolution-apply").click();
       assert.equal((await calls("rdp_reconnect")).length,reconnectBeforeCustom,"invalid custom resolution must not reconnect");
       assert.equal((await calls("rdp_save_resolution")).length,savesBeforeCustom,"invalid custom resolution must not persist");
      await page.locator("#rdp-resolution-width").fill("1600");
      await page.locator("#rdp-resolution-apply").click();
       await waitForCall("rdp_reconnect",reconnectBeforeCustom+1);
       await waitForCall("rdp_save_resolution",savesBeforeCustom+1);
      await page.locator("#rdp-resolution-dialog").waitFor({state:"hidden"});
      assert.equal((await calls("rdp_reconnect")).length,reconnectBeforeCustom+1,"applying a valid custom resolution reconnects exactly once");
      assert.deepEqual((await calls("rdp_reconnect")).at(-1),{id:"profile-1",bounds:await physicalBounds("#embedded-surface"),desktopSize:{width:1600,height:900}});
      await page.waitForFunction(()=>document.getElementById("session-resolution").textContent==="1600 × 900");
       assert.deepEqual((await calls("rdp_save_resolution")).at(-1),{id:"profile-1",desktopSize:{width:1600,height:900}});
       assert.equal((await calls("rdp_save_resolution")).length,savesBeforeCustom+1,"custom resolution saves exactly once");
       const configAfterResolution=await page.evaluate(()=>window.fixture.config());
       const expectedConfig=structuredClone(configBeforeResolution);
       Object.assign(expectedConfig.profiles.find(profile=>profile.id==="profile-1"),{width:1600,height:900});
       assert.deepEqual(configAfterResolution,expectedConfig,"resolution picking updates only the target dimensions");
       assert.equal((await calls("save_config")).length,savesBeforeResolution,"resolution picking uses the targeted save command");
      await page.evaluate(()=>window.fixture.fire("rdp-window-hidden"));
     await page.waitForFunction(()=>window.fixture.calls.filter(([command])=>command==="present_embedded").at(-1)?.[1].bounds===null);
     await page.evaluate(()=>window.fixture.fire("rdp-window-shown"));
     await page.waitForFunction(()=>window.fixture.calls.filter(([command])=>command==="present_embedded").at(-1)?.[1].id==="profile-1");
    await page.locator("#detach-session").click();
    await waitForCall("detach_embedded");
    assert.deepEqual((await calls("detach_embedded")).at(-1),{id:"profile-1",name:"现有连接"});
    await page.locator("#detached-actions").waitFor({state:"visible"});
    await page.evaluate(()=>window.fixture.fire("rdp-session-location",{id:"profile-1",detached:true}));
    assert.equal(await sessionItem("现有连接").locator("small").textContent(),"独立窗口");
    await page.locator("#reattach-session").click();
    await waitForCall("reattach_embedded");
    assert.deepEqual((await calls("reattach_embedded")).at(-1),{id:"profile-1"});
    await page.evaluate(()=>window.fixture.fire("rdp-session-location",{id:"profile-1",detached:false}));
    await page.locator("#detached-actions").waitFor({state:"hidden"});
    await page.waitForFunction(()=>window.fixture.calls.filter(([command])=>command==="present_embedded").at(-1)?.[1].id==="profile-1");
    assert.equal((await calls("connect_embedded")).length,connectionCount,"display changes must not reconnect");
    assert.equal((await calls("disconnect_embedded")).length,disconnectionCount,"display changes must not disconnect");
     assert.equal(await sessionItem("第二连接").count(),1);
    assert.equal(await sessionItem("现有连接").count(),1);
    await page.locator("#back-connections").click();
   assert.equal(await page.locator("#groups .group-button").filter({hasText:"工作"}).getAttribute("aria-current"),"true");
   assert.equal(await page.locator(".profile").count(),1);
   assert.equal(await page.locator("#view-grid").getAttribute("aria-pressed"),"true");
   assert.equal(await page.locator("#shortcut-label").textContent(),"Ctrl + Shift + K");
    const persisted=await page.evaluate(()=>window.fixture.config());
    const persistedProfile=persisted.profiles.find(profile=>profile.id==="profile-1");
     assert.deepEqual({width:persistedProfile.width,height:persistedProfile.height},{width:1600,height:900},"manual resolution remains saved");
   assert.equal(persisted.silent_start,true);
   assert.equal(persisted.close_to_tray,false);
     assert.equal(persisted.minimize_to_tray,false);
     await page.evaluate(groupId=>window.fixture.prepareRestore({selected_group:groupId,session_ids:["profile-1"],active_session:"profile-1",show_sessions:true}),group.id);
     await page.reload();
     await page.locator("#session-view").waitFor({state:"visible"});
     await page.evaluate(()=>window.fixture.fire("rdp-window-shown"));
     await waitForCall("connect_embedded");
     const restoredAfterResolution=(await calls("connect_embedded"))[0];
     assert.equal(restoredAfterResolution.profile.id,"profile-1");
     assert.deepEqual({width:restoredAfterResolution.profile.width,height:restoredAfterResolution.profile.height},{width:1600,height:900},"restored connection uses the manually saved resolution");
     await page.locator("#back-connections").click();
     await page.locator("#settings-open").click();
     await page.locator(`#${resolutionPanel.replace("panel","tab")}`).click();
     assert.equal(await page.locator("#default-width").inputValue(),"1600");
     assert.equal(await page.locator("#default-height").inputValue(),"900");
    await settingsTab("startup").click();
    assert.equal(await page.locator("#autostart").isChecked(),true);
    assert.equal(await page.locator("#silent-start").isChecked(),true);
    await settingsTab("window").click();
    assert.equal(await page.locator("#close-to-tray").isChecked(),false);
    assert.equal(await page.locator("#minimize-to-tray").isChecked(),false);
    await settingsTab("shortcuts").click();
   assert.equal(await page.locator("#open-shortcut").inputValue(),"Ctrl+Shift+K");
   await page.locator('#settings-dialog [data-close="settings-dialog"]').click();
   await page.locator("#view-list").click();
   await page.waitForFunction(()=>window.fixture.config().view_mode==="list");
   assert.equal(await page.locator("#view-list").getAttribute("aria-pressed"),"true");
    await editProfile("现有连接");
    for(const [name,checked] of [["redirect_clipboard",false],["redirect_drives",false],["redirect_printers",true],["redirect_smart_cards",true]])
     assert.equal(await editorField(name).isChecked(),checked,`${name} survives reopening`);
     for(const [name,value] of [["scale_percent","125"],["color_depth","16"],["width","1600"],["height","900"]])
     assert.equal(await editorField(name).inputValue(),value,`${name} survives reopening`);
    await openSshEditor();
    for(const [name,value] of [["ssh_port","2222"],["ssh_username","ssh-user"],["ssh_identity_file","C:\\keys\\id_ed25519"],["ssh_certificate_file","C:\\keys\\id_ed25519-cert.pub"],["ssh_password",""]])
     assert.equal(await editorField(name).inputValue(),value,`${name} survives reload`);
    assert.equal(await page.locator("#forget-ssh-credential-label").isVisible(),true);
   assert.equal(await page.locator("[name=password]").inputValue(),"");
   await page.locator("[name=forget_credential]").check();
   await page.locator("#save").click();
   await page.locator("#editor-dialog").waitFor({state:"hidden"});
   assert.deepEqual((await calls("save_config")).at(-1).credential,{action:"remove",id:"profile-1"});
   assert.deepEqual(await page.evaluate(()=>window.fixture.credentials()),[]);
   assert.deepEqual(await page.evaluate(()=>window.fixture.sshCredentials()),["profile-1"],"removing the RDP credential must retain the SSH credential");
   await editProfile("现有连接");
   await openSshEditor();
   assert.equal(await page.locator("#forget-credential-label").isVisible(),false);
   assert.equal(await page.locator("#forget-ssh-credential-label").isVisible(),true);
   await editorField("forget_ssh_credential").check();
   await page.locator("#save").click();
   await page.locator("#editor-dialog").waitFor({state:"hidden"});
   assert.deepEqual((await calls("save_config")).at(-1).credentials,[{kind:"ssh",action:"remove",id:"profile-1"}]);
   assert.deepEqual(await page.evaluate(()=>window.fixture.sshCredentials()),[]);
   for(const args of await calls("save_workspace")){
    assert.deepEqual(Object.keys(args.workspace).sort(),["active_session","selected_group","session_ids","show_sessions"]);
    assert.ok(!JSON.stringify(args).includes("placeholder"));
   }
   await page.waitForFunction(groupId=>window.fixture.workspace().selected_group===groupId,group.id);
   await page.evaluate(groupId=>window.fixture.prepareRestore({selected_group:groupId,session_ids:["profile-1","profile-2"],active_session:"profile-1",show_sessions:true}),group.id);
   await page.reload();
   await page.locator("#session-view").waitFor({state:"visible"});
   await page.evaluate(()=>window.fixture.fire("rdp-window-shown"));
   await page.waitForTimeout(250);
   assert.equal((await calls("connect_embedded")).length,0,"removed credentials must not auto-connect");
   await page.locator("#back-connections").click();
   await checkOverflow();

   if(devMode){await page.locator("#devtools").click();await waitForCall("window_action");assert.ok((await calls("window_action")).some(args=>args.action==="toggle_devtools"));}
   assert.equal(await page.locator("#drag-area").getAttribute("data-tauri-drag-region"),"");
   for(const [id,action] of [["maximize","toggle_maximize"],["minimize","minimize"],["close","close"]]){
    await page.locator("#"+id).click();
    await page.waitForFunction(action=>window.fixture.calls.some(([command,args])=>command==="window_action"&&args.action===action),action);
   }
   await page.locator("#hide").click();
     await waitForCall("hide");
     await checkOverflow();

     // Seed an isolated ordering fixture after the existing RDP scenarios.
     await page.evaluate(()=>{
      const config=window.fixture.config(),base=config.profiles[0];
      config.groups=[{id:"group-a",name:"排序甲"},{id:"group-b",name:"排序乙"},{id:"group-c",name:"排序丙"}];
      config.profiles=[
       {...base,id:"sort-1",name:"排序连接一",group_id:"group-a"},
        {...base,id:"sort-2",name:"排序连接二",group_id:"group-b",width:null,height:null,advanced:{}},
       {...base,id:"sort-3",name:"排序连接三",group_id:"group-a"},
       {...base,id:"sort-4",name:"排序连接四",group_id:null},
       {...base,id:"sort-5",name:"排序连接五",group_id:"group-a"}
      ];
      config.default_id="sort-1";
      config.view_mode="list";
      localStorage.setItem("fixture-config",JSON.stringify(config));
      localStorage.setItem("fixture-workspace",JSON.stringify({selected_group:"all",session_ids:[],active_session:null,show_sessions:false}));
      localStorage.setItem("fixture-visible","true");
     });
      await page.reload();
      await page.locator('#profiles [data-sort-id="sort-1"] [data-sort-handle]').waitFor();
      if(viewport.width===1040&&devMode){
       const separator=page.getByRole("separator",{name:"调整分组栏宽度"});
       const box=await separator.boundingBox();
       const previousWidth=(await page.evaluate(()=>window.fixture.config())).sidebar_width;
       await page.mouse.move(box.x+box.width/2,box.y+box.height/2);
       await page.mouse.down();
       await page.mouse.move(box.x+box.width/2+65,box.y+box.height/2,{steps:8});
       await page.mouse.up();
       await page.waitForFunction(width=>window.fixture.config().sidebar_width>width,previousWidth);
       const savedWidth=(await page.evaluate(()=>window.fixture.config())).sidebar_width;
       await page.reload();
       await page.locator('#profiles [data-sort-id="sort-1"]').waitFor();
       assert.equal((await page.evaluate(()=>window.fixture.config())).sidebar_width,savedWidth,"sidebar width survives reload");
       assert.equal(await page.evaluate(()=>getComputedStyle(document.documentElement).getPropertyValue('--sidebar-width').trim()),`${savedWidth}px`);
      }
     const sortItem=(container,id)=>page.locator(`#${container} [data-sort-id="${id}"]`);
     const order=container=>page.locator(`#${container} [data-sort-id]`).evaluateAll(items=>items.map(item=>item.dataset.sortId));
     const savedOrder=container=>page.evaluate(container=>window.fixture.config()[container].map(item=>item.id),container);
     const waitForOrder=(container,expected)=>page.waitForFunction(({container,expected})=>
      JSON.stringify(window.fixture.config()[container].map(item=>item.id))===JSON.stringify(expected),{container,expected},{timeout:5000});
      const dragBefore=async(container,source,target,{label=false,feedback=true}={})=>{
       const origin=sortItem(container,source).locator(label?'.group-name':'[data-sort-handle]');
       const destination=sortItem(container,target);
       await destination.scrollIntoViewIfNeeded();
       await origin.scrollIntoViewIfNeeded();
       const start=await origin.boundingBox(),end=await destination.boundingBox();
       assert.ok(start&&end,`${container} drag endpoints must be visible`);
       await page.mouse.move(start.x+start.width/2,start.y+start.height/2);
       await page.mouse.down();
       const x=Math.max(1,Math.min(viewport.width-1,end.x+Math.min(12,end.width/4)));
       const y=Math.max(1,Math.min(viewport.height-1,end.y+Math.min(8,end.height/4)));
       await page.mouse.move(x,y,{steps:12});
       if(feedback)assert.equal(await destination.evaluate(element=>element.classList.contains('sort-before')),true,`${container} insertion feedback at ${x},${y}; start ${JSON.stringify(start)}, target ${JSON.stringify(end)}; hit ${await page.evaluate(([x,y])=>document.elementFromPoint(x,y)?.outerHTML.slice(0,300),[x,y])}`);
       await page.mouse.up();
     };
     const groupRows=page.locator('#groups .group-row');
     assert.deepEqual((await groupRows.locator('.group-name').allTextContents()).slice(0,2),["全部连接","未分组"]);
     assert.equal(await groupRows.nth(0).locator('[data-sort-handle]').count(),0);
     assert.equal(await groupRows.nth(1).locator('[data-sort-handle]').count(),0);
     assert.equal(await groupRows.nth(0).getAttribute('data-sort-id'),null);
     assert.equal(await groupRows.nth(1).getAttribute('data-sort-id'),null);
     assert.deepEqual(await order("groups"),["group-a","group-b","group-c"]);
     let saveCount=(await calls("save_config")).length;
     await dragBefore("groups","group-c","group-a");
     await waitForOrder("groups",["group-c","group-a","group-b"]);
     assert.ok((await calls("save_config")).length>saveCount,"group drag must save config");
     assert.deepEqual(await order("groups"),["group-c","group-a","group-b"]);
     assert.deepEqual((await groupRows.locator('.group-name').allTextContents()).slice(0,2),["全部连接","未分组"]);
      saveCount=(await calls("save_config")).length;
      await dragBefore("groups","group-a","group-b",{label:true});
     assert.deepEqual(await savedOrder("groups"),["group-c","group-a","group-b"]);
      assert.equal((await calls("save_config")).length,saveCount,"no-op drag must not save");
      await dragBefore("groups","group-b","group-c",{label:true});
      await waitForOrder("groups",["group-b","group-c","group-a"]);
      assert.equal(await page.locator('#groups .group-button').filter({hasText:"全部连接"}).getAttribute("aria-current"),"true","dragging the label must not select the group");
      // Move group B after C to restore the order used by the later checks.
      const groupC=await sortItem("groups","group-c").boundingBox();
      const groupB=await sortItem("groups","group-b").locator('[data-sort-handle]').boundingBox();
      await page.mouse.move(groupB.x+groupB.width/2,groupB.y+groupB.height/2);
      await page.mouse.down();
      await page.mouse.move(groupC.x+groupC.width/2,groupC.y+groupC.height-4,{steps:12});
      assert.equal(await sortItem("groups","group-c").evaluate(element=>element.classList.contains('sort-after')),true);
      await page.mouse.up();
      await waitForOrder("groups",["group-c","group-b","group-a"]);
      await dragBefore("groups","group-a","group-b");
      await waitForOrder("groups",["group-c","group-a","group-b"]);
     await page.reload();
     await sortItem("groups","group-c").waitFor();
     assert.deepEqual(await order("groups"),["group-c","group-a","group-b"],"group order survives reload");
     assert.deepEqual(await savedOrder("groups"),["group-c","group-a","group-b"]);

     saveCount=(await calls("save_config")).length;
     await dragBefore("profiles","sort-3","sort-1");
     await waitForOrder("profiles",["sort-3","sort-1","sort-2","sort-4","sort-5"]);
     assert.ok((await calls("save_config")).length>saveCount,"list drag must save config");
     assert.deepEqual(await order("profiles"),await savedOrder("profiles"));
     await page.locator("#view-grid").click();
     await page.waitForFunction(()=>window.fixture.config().view_mode==="grid");
     assert.deepEqual(await order("profiles"),["sort-3","sort-1","sort-2","sort-4","sort-5"],"grid uses list order");
     await dragBefore("profiles","sort-1","sort-3");
     await waitForOrder("profiles",["sort-1","sort-3","sort-2","sort-4","sort-5"]);
     assert.deepEqual(await order("profiles"),await savedOrder("profiles"),"grid drag updates config order");
     await page.locator('#groups .group-button').filter({hasText:"排序甲"}).click();
     assert.deepEqual(await order("profiles"),["sort-1","sort-3","sort-5"]);
     const memberships=await page.evaluate(()=>Object.fromEntries(window.fixture.config().profiles.map(profile=>[profile.id,profile.group_id])));
     await dragBefore("profiles","sort-5","sort-1");
     await waitForOrder("profiles",["sort-5","sort-1","sort-2","sort-4","sort-3"]);
     assert.deepEqual(await order("profiles"),["sort-5","sort-1","sort-3"]);
     assert.deepEqual(await page.evaluate(()=>Object.fromEntries(window.fixture.config().profiles.map(profile=>[profile.id,profile.group_id]))),memberships,"filtered drag preserves group membership");
     await page.locator('#groups .group-button').filter({hasText:"全部连接"}).click();
     assert.deepEqual(await order("profiles"),["sort-5","sort-1","sort-2","sort-4","sort-3"],"hidden profile slots stay fixed");
     await page.reload();
     await sortItem("profiles","sort-5").waitFor();
     assert.deepEqual(await order("profiles"),["sort-5","sort-1","sort-2","sort-4","sort-3"],"profile order survives reload");

     await sortItem("profiles","sort-5").getByRole("button",{name:"连接 排序连接五",exact:true}).click();
     await page.waitForFunction(()=>document.getElementById("session-status").textContent==="已连接");
     assert.deepEqual(await page.locator("#session-list .session-group-name").allTextContents(),["排序丙","排序甲","排序乙","未分组"]);
     saveCount=(await calls("save_config")).length;
      await dragBefore("session-list","sort-5","sort-2",{feedback:false});
     assert.equal((await calls("save_config")).length,saveCount,"session drag cannot cross groups");
       await dragBefore("session-list","sort-3","sort-1");
        await waitForOrder("profiles",["sort-5","sort-3","sort-2","sort-4","sort-1"]);
       assert.equal(await sortItem("session-list","sort-5").locator(".session-list-item").getAttribute("aria-current"),"true");

       // A pending target in another group must connect without modifying saved profiles.
       const profilesBeforePending=await page.evaluate(()=>window.fixture.config().profiles);
       assert.equal(await sortItem("session-list","sort-5").count(),1);
       assert.equal(await sortItem("session-list","sort-2").count(),1);
       assert.equal(await sortItem("session-list","sort-2").locator(".session-list-item small").first().textContent(),"待连接");
       const connectionsBeforePending=(await calls("connect_embedded")).length;
       await sortItem("session-list","sort-2").locator(".session-list-item").click();
       await waitForCall("connect_embedded",connectionsBeforePending+1);
       const pendingConnection=(await calls("connect_embedded")).at(-1);
       assert.equal(pendingConnection.profile.id,"sort-2");
       assert.deepEqual({width:pendingConnection.profile.width,height:pendingConnection.profile.height},{width:null,height:null},"pending target inherits the global resolution in the backend");
       await sortItem("session-list","sort-2").locator(".session-dot.online").waitFor();
       assert.deepEqual(await page.evaluate(()=>window.fixture.config().profiles),profilesBeforePending,"connecting a pending target preserves the saved list");
       await sortItem("session-list","sort-5").locator(".session-list-item").click();
       await page.waitForFunction(()=>document.querySelector('#session-list .session-list-item[aria-current="true"] strong')?.textContent.includes("排序连接五"));
       const disconnectsBeforeClose=(await calls("disconnect_embedded")).length;
       await page.getByRole("button",{name:"关闭会话 排序连接二",exact:true}).click();
       await waitForCall("disconnect_embedded",disconnectsBeforeClose+1);
       assert.deepEqual((await calls("disconnect_embedded")).at(-1),{id:"sort-2"},"the close button disconnects its own target");
       await page.waitForFunction(()=>!document.querySelector('[aria-label="关闭会话 排序连接二"]'));
       assert.equal(await sortItem("session-list","sort-5").locator(".session-list-item").getAttribute("aria-current"),"true","closing a background tab keeps the active tab");
       assert.deepEqual(await page.evaluate(()=>window.fixture.config().profiles),profilesBeforePending,"closing a session preserves the saved list");

      if(viewport.width===1040&&devMode){
       await page.locator("#back-connections").click();
       await sortItem("profiles","sort-4").getByRole("button",{name:"删除 排序连接四"}).click();
       await page.locator("#confirm-dialog").waitFor({state:"visible"});
       await page.keyboard.press("Escape");
       await page.locator("#confirm-dialog").waitFor({state:"hidden"});
       assert.ok((await savedOrder("profiles")).includes("sort-4"),"cancelling deletion preserves the profile");
       await sortItem("profiles","sort-4").getByRole("button",{name:"删除 排序连接四"}).click();
       await page.locator("#confirm-accept").click();
       await page.waitForFunction(()=>!window.fixture.config().profiles.some(profile=>profile.id==="sort-4"));
       await page.locator("#batch-delete").click();
       await page.locator("#batch-select-all").click();
       assert.equal(await page.locator("#profiles .batch-checkbox:checked").count(),4);
       await page.getByRole("checkbox",{name:"选择 排序连接一"}).uncheck();
       await page.locator("#batch-delete-confirm").click();
       await page.locator("#confirm-dialog").waitFor({state:"visible"});
       assert.match(await page.locator("#confirm-message").textContent(),/3/);
       await page.keyboard.press("Escape");
       await page.locator("#confirm-dialog").waitFor({state:"hidden"});
       assert.equal((await savedOrder("profiles")).length,4);
       await page.locator("#batch-delete-confirm").click();
       await page.locator("#confirm-accept").click();
       await waitForOrder("profiles",["sort-1"]);
       assert.equal(await page.locator("#batch-controls").isVisible(),false);

       await page.locator("#bulk-add").click();
       await page.locator("#bulk-urls").fill("rdp://alpha:fixture-secret-a@bulk-a.example\nnot-an-rdp-url");
       const beforeBulk=(await calls("save_config")).length;
       await page.locator("#bulk-add-confirm").click();
       assert.match(await page.locator("#bulk-error").textContent(),/2/);
       assert.equal((await calls("save_config")).length,beforeBulk,"invalid batch must not save");
       await page.locator("#bulk-urls").fill("rdp://alpha:fixture-secret-a@bulk-a.example\nrdp://beta:fixture-secret-b@bulk-b.example:3390\nrdp://alpha:ignored-secret@bulk-a.example");
       await page.locator("#bulk-add-confirm").click();
       await page.locator("#bulk-add-dialog").waitFor({state:"hidden"});
       const bulkSave=(await calls("save_config")).at(-1);
       assert.equal(bulkSave.credentials.length,2);
       assert.deepEqual(bulkSave.credentials.map(entry=>entry.password),["fixture-secret-a","fixture-secret-b"]);
       assert.ok(!JSON.stringify(bulkSave.config).includes("fixture-secret"));
       assert.deepEqual(bulkSave.config.profiles.slice(-2).map(profile=>[profile.host,profile.port]),[["bulk-a.example",3389],["bulk-b.example",3390]]);
       assert.deepEqual(bulkSave.config.profiles.slice(-2).map(profile=>profile.advanced.color_depth),[16,16]);
        await page.waitForFunction(()=>document.getElementById("bulk-urls").value==="");

       const [download]=await Promise.all([page.waitForEvent("download"),page.locator("#export-connections").click()]);
       const chunks=[];
       for await(const chunk of await download.createReadStream())chunks.push(chunk);
       const exportedText=Buffer.concat(chunks).toString("utf8");
       assert.ok(!exportedText.includes("fixture-secret"),"export must exclude credentials");
       const exported=JSON.parse(exportedText);
       assert.equal(exported.format,"rdp-quick");
       assert.ok(!Object.hasOwn(exported,"credentials"));
       const imported=structuredClone(exported);
       imported.profiles.push({...imported.profiles[0],id:"import-profile",name:"导入连接",host:"import.example",group_id:imported.groups[0].id});
       imported.profiles.push({...imported.profiles[0],id:"import-variant",name:"同一主机的另一条连接",advanced:{font_antialias:true}});
       const beforeImport=await page.evaluate(()=>window.fixture.config());
       await page.locator("#import-file").setInputFiles({name:"connections.json",mimeType:"application/json",buffer:Buffer.from(JSON.stringify(imported))});
       await page.waitForFunction(()=>window.fixture.config().profiles.some(profile=>profile.host==="import.example"));
       const afterImport=await page.evaluate(()=>window.fixture.config());
       assert.equal(afterImport.profiles.length,beforeImport.profiles.length+2,"import merges equivalent entries and retains connection variants");
       assert.equal(afterImport.groups.length,beforeImport.groups.length,"import merges matching groups");
       const newProfile=afterImport.profiles.find(profile=>profile.host==="import.example");
       assert.equal(newProfile.group_id,beforeImport.groups[0].id);
       assert.notEqual(newProfile.id,"import-profile");
       assert.equal(afterImport.profiles.at(-1).advanced.font_antialias,true);
       assert.equal(afterImport.sidebar_width,beforeImport.sidebar_width);
       assert.equal(afterImport.default_id,beforeImport.default_id);
       assert.equal(afterImport.view_mode,beforeImport.view_mode);
       const invalidImport=structuredClone(exported);
       invalidImport.profiles[0].password="injected-secret";
       const beforeInvalid=(await calls("save_config")).length;
       await page.locator("#import-file").setInputFiles({name:"invalid.json",mimeType:"application/json",buffer:Buffer.from(JSON.stringify(invalidImport))});
       await page.waitForFunction(()=>document.getElementById("status").textContent.includes("导入失败"));
       assert.equal((await calls("save_config")).length,beforeInvalid,"import rejects credential fields");

       const beforeSearch=(await calls("connect_embedded")).length;
       await page.keyboard.press("Control+p");
       await page.locator("#quick-search-dialog").waitFor({state:"visible"});
       await page.locator("#quick-search-input").fill("import.example");
       assert.equal(await page.locator('#quick-search-results [role="option"]').count(),1);
       await page.locator("#quick-search-input").press("ArrowDown");
       await page.locator("#quick-search-input").press("Enter");
       await waitForCall("connect_embedded",beforeSearch+1);
       assert.equal((await calls("connect_embedded")).at(-1).profile.host,"import.example");
      }

      await page.goto(origin+"/detached.html");
     await page.waitForFunction(()=>document.getElementById("detached-name").textContent==="独立连接");
     assert.equal(await page.evaluate(()=>!document.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true}))),true,"detached view suppresses the context menu");
    assert.equal(await page.locator("#detached-status").textContent(),"正在连接");
     assert.equal((await calls("present_detached")).length,0,"the detached view must wait for its native host");
    await page.evaluate(()=>{
     window.fixture.setStatus({ready:true,state:"connected"});
     window.fixture.fire("rdp-detached-ready");
    });
    await page.waitForFunction(()=>document.getElementById("detached-status").textContent==="已连接");
    await page.waitForFunction(()=>window.fixture.calls.some(([command,args])=>command==="present_detached"&&args.bounds));
    const detachedBounds=await page.locator("#detached-surface").evaluate(element=>{
     const rect=element.getBoundingClientRect(),scale=window.devicePixelRatio;
     const x=Math.round(Math.max(0,rect.left)*scale),y=Math.round(Math.max(0,rect.top)*scale);
     return {x,y,width:Math.round(Math.min(window.innerWidth,rect.right)*scale)-x,height:Math.round(Math.min(window.innerHeight,rect.bottom)*scale)-y};
    });
     assert.deepEqual((await calls("present_detached")).find(args=>args.bounds).bounds,detachedBounds);
     await page.setViewportSize({width:viewport.width-40,height:viewport.height-35});
     const resizedDetachedBounds=await physicalBounds("#detached-surface");
     assert.notDeepEqual(resizedDetachedBounds,detachedBounds,"resize must change the detached physical viewport");
     await page.locator("#detached-reconnect").click();
     await waitForCall("rdp_reconnect");
     await page.waitForFunction(()=>!document.getElementById("detached-reconnect").disabled);
       assert.deepEqual((await calls("rdp_reconnect")).at(-1),{bounds:resizedDetachedBounds});
       assert.equal((await calls("rdp_save_resolution")).length,0,"detached viewport reconnect must not persist resolution");
      await page.waitForFunction(size=>document.getElementById("detached-resolution").textContent===`${size.width} × ${size.height}`,resizedDetachedBounds);
     assert.equal((await calls("connect_embedded")).length,0,"detached reconnect must not create a new control");
     assert.equal((await calls("disconnect_embedded")).length,0,"detached reconnect must not destroy the control");
      await page.setViewportSize(viewport);
      const detachedNormalBounds=await physicalBounds("#detached-surface");
      const detachedReconnectBeforeFullscreen=(await calls("rdp_reconnect")).length;
      await page.locator("#detached-fullscreen").click();
    await page.waitForFunction(()=>document.getElementById("detached-fullscreen").getAttribute("aria-pressed")==="true");
    assert.deepEqual((await calls("rdp_fullscreen")).at(-1),{fullscreen:true});
      const detachedFullscreenBounds={x:0,y:0,width:Math.round(viewport.width*1.5),height:Math.round(viewport.height*1.5)};
      assert.deepEqual(await physicalBounds("#detached-surface"),detachedFullscreenBounds);
      await waitForCall("rdp_reconnect",detachedReconnectBeforeFullscreen+1);
       assert.deepEqual((await calls("rdp_reconnect")).at(-1),{bounds:detachedFullscreenBounds});
       assert.equal((await calls("rdp_save_resolution")).length,0,"detached automatic fullscreen fit must not persist resolution");
      await page.locator("#fullscreen-menu-toggle").click();
      assert.equal(await page.locator("#fullscreen-menu").isVisible(),true);
       await waitForFullscreenOverlay("present_detached");
      await page.keyboard.press("Escape");
      assert.equal(await page.locator("#fullscreen-menu").isVisible(),false);
      assert.equal(await page.locator("#fullscreen-menu-toggle").isVisible(),true);
      await page.locator("#fullscreen-menu-toggle").click();
      await page.locator("#fullscreen-next").click();
      await waitForCall("rdp_cycle");
      assert.deepEqual((await calls("rdp_cycle")).at(-1),{direction:1});
      await page.keyboard.press("Alt+ArrowLeft");
      await waitForCall("rdp_cycle",2);
      assert.deepEqual((await calls("rdp_cycle")).at(-1),{direction:-1});
      await page.waitForFunction(()=>document.getElementById("detached-status").textContent==="已连接");
      const detachedReconnectBeforeExit=(await calls("rdp_reconnect")).length;
      await page.locator("#fullscreen-menu-toggle").click();
      await page.locator("#fullscreen-exit").click();
      await page.waitForFunction(()=>document.getElementById("detached-fullscreen").getAttribute("aria-pressed")==="false");
      assert.deepEqual((await calls("rdp_fullscreen")).at(-1),{fullscreen:false});
       await waitForCall("rdp_reconnect",detachedReconnectBeforeExit+1);
        assert.deepEqual((await calls("rdp_reconnect")).at(-1),{bounds:detachedNormalBounds});
        assert.equal((await calls("rdp_save_resolution")).length,0,"detached fullscreen exit fit must not persist resolution");
        await checkResolutionChange({trigger:"#detached-resolution-picker",value:"1920x1080",desktopSize:{width:1920,height:1080},surface:"#detached-surface",label:"#detached-resolution",profileId:"sort-1"});
        const detachedReconnectBeforeCustom=(await calls("rdp_reconnect")).length;
        const detachedSavesBeforeCustom=(await calls("rdp_save_resolution")).length;
       await chooseResolution("#detached-resolution-picker","custom");
       await page.locator("#rdp-resolution-width").fill("1600");
       await page.locator("#rdp-resolution-height").fill("0");
       if(await page.locator("#rdp-resolution-apply").isEnabled())await page.locator("#rdp-resolution-apply").click();
        assert.equal((await calls("rdp_reconnect")).length,detachedReconnectBeforeCustom,"invalid detached custom resolution must not reconnect");
        assert.equal((await calls("rdp_save_resolution")).length,detachedSavesBeforeCustom,"invalid detached resolution must not persist");
       await page.locator("#rdp-resolution-height").fill("900");
       await page.locator("#rdp-resolution-apply").click();
        await waitForCall("rdp_reconnect",detachedReconnectBeforeCustom+1);
        await waitForCall("rdp_save_resolution",detachedSavesBeforeCustom+1);
       await page.locator("#rdp-resolution-dialog").waitFor({state:"hidden"});
       assert.equal((await calls("rdp_reconnect")).length,detachedReconnectBeforeCustom+1);
       assert.deepEqual((await calls("rdp_reconnect")).at(-1),{bounds:await physicalBounds("#detached-surface"),desktopSize:{width:1600,height:900}});
       await page.waitForFunction(()=>document.getElementById("detached-resolution").textContent==="1600 × 900");
        assert.deepEqual((await calls("rdp_save_resolution")).at(-1),{desktopSize:{width:1600,height:900}});
        assert.equal((await calls("rdp_save_resolution")).length,detachedSavesBeforeCustom+1,"detached custom resolution saves exactly once");
        const detachedProfile=await page.evaluate(()=>window.fixture.config().profiles.find(profile=>profile.id==="sort-1"));
        assert.deepEqual({width:detachedProfile.width,height:detachedProfile.height},{width:1600,height:900},"detached manual resolution updates the profile");
        assert.equal((await calls("save_config")).length,0,"detached resolution picking uses the targeted save command");
      await page.evaluate(()=>window.fixture.setStatus({state:"disconnected"}));
     await page.waitForFunction(()=>document.getElementById("detached-status").textContent==="已断开");
     await page.waitForFunction(()=>window.fixture.calls.filter(([command])=>command==="present_detached").at(-1)?.[1].bounds===null);
     await page.locator("#detached-reattach").click();
    await waitForCall("reattach_embedded");
    assert.deepEqual((await calls("reattach_embedded")).at(-1),{});
    assert.equal((await calls("connect_embedded")).length,0);
    assert.equal((await calls("disconnect_embedded")).length,0);
    assert.deepEqual(errors,[]);
   console.log(`${viewport.width}x${viewport.height} ${devMode?"dev":"release"}: mocked UI smoke passed`);
   await context.close();
  }
 }
}finally{await browser?.close();await new Promise(resolve=>server.close(resolve));}
