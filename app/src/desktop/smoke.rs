// Launch after generating the WebAssembly assets, in a desktop session:
// cargo run --locked -p meternest -- --desktop-smoke
use super::AppHandle;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub fn launch(app: &AppHandle) -> super::Result<()> {
    let mut store = crate::store::Store::in_memory();
    store.set("workBuddyAccounts", serde_json::json!({
        "fixture-one":{"name":"Smoke WorkBuddy One","browser_authorized":true,"balance":{"balance":123},"at":1766301240000_i64},
        "fixture-two":{"name":"Smoke WorkBuddy Two","browser_authorized":true,"needs_login":true}
    }))?;
    let (mut core, receiver) = crate::build_core(app.clone(), false, store);
    let handle = core.handle.clone();
    app.set_core(handle.clone());
    core.ready = true;
    crate::desktop::install_tray(crate::tray_menu("zh-Hans")?)?;
    std::thread::spawn(move || crate::core::run_loop(core, receiver));
    handle.post_job(Box::new(|core| {
        if !crate::windows::ensure_panel_window(core) {
            core.app.exit(1);
            return;
        }
        let app = core.app.clone();
        std::thread::spawn(move || run(&app));
    }));
    Ok(())
}

fn run(app: &AppHandle) {
    let result = verify(app, "panel", r#"
        const state = await window.__METER_NEST__.invoke('codex_monitor_read', {});
        const byId = id => document.getElementById(id);
        for(let i=0;i<60 && !byId('proxy-launch').offsetWidth;i++) await new Promise(r=>setTimeout(r,50));
        const pause = ms => new Promise(resolve => setTimeout(resolve,ms));
        const before = document.body.getBoundingClientRect();
        window.checkInitialSwitches = () => new Promise((resolve,reject)=>{
          const timeout=setTimeout(()=>reject(Error('Settings did not become visible')),3000);
          const observer=new MutationObserver(()=>{
            const frame=byId('inline-settings');
            if(frame?.style.visibility!=='visible') return;
            observer.disconnect();
            clearTimeout(timeout);
            try {
              const inputs=frame.contentDocument.querySelectorAll('#general-settings input[type=checkbox]');
              if(inputs.length!==7) throw Error('Unexpected general switch count');
              const values={};
              for(const el of inputs) {
                const style=frame.contentWindow.getComputedStyle(el,'::before');
                const x=style.transform==='none'?0:new DOMMatrix(style.transform).m41;
                if(x!==(el.checked?14:0) || el.getAnimations().length)
                  throw Error('Initial switch transition '+[el.id,el.checked,x]);
                values[el.id]=el.checked;
              }
              resolve(values);
            } catch(error) { reject(error); }
          });
          observer.observe(document.body,{attributes:true,subtree:true,attributeFilter:['style']});
          byId('open-settings').click();
        });
        await window.checkInitialSwitches();
        const embedded = () => byId('inline-settings')?.contentDocument;
        for(let i=0;i<60 && !embedded()?.body?.dataset.ready;i++) await pause(50);
        let inner = embedded();
        if (!inner?.body?.dataset.ready) throw Error('Embedded settings failed '+inner?.body?.innerText.slice(0,90));
        for (const page of ['general','network','about']) {
          inner.getElementById('tab-'+page).click();
          await pause(100);
          const area = inner.querySelector('.settings-sections');
          const frame = byId('inline-settings').getBoundingClientRect();
          if(inner.getElementById(page+'-settings').hidden || area.scrollWidth>area.clientWidth+1 ||
              frame.width!==before.width || frame.height!==before.height || frame.x!==before.x || frame.y!==before.y)
            throw Error('Embedded '+page+' '+[area.scrollWidth,area.clientWidth,frame.width,frame.height,before.width,before.height]);
        }
        const field = key => inner.getElementById(key);
        const icon=inner.querySelector('.about-icon').getBoundingClientRect();
        const name=inner.querySelector('.about-identity div').getBoundingClientRect();
        if(Math.abs((icon.left+name.right-inner.body.clientWidth)/2)>1) throw Error('About identity off center');
        if(inner.querySelector('.about-identity').offsetHeight>90) throw Error('About heading too tall');
        if(inner.querySelector('dialog[open]')) throw Error('Unexpected settings error');
        field('tab-general').click();
        const read = () => window.__METER_NEST__.invoke('meternest_settings_read', {});
        const original = (await read()).theme;
        const themes = [...inner.querySelectorAll('[data-theme-choice]')].map(button=>button.dataset.themeChoice);
        for (const theme of [...themes,original]) {
          inner.querySelector('[data-theme-choice="'+theme+'"]').click();
          await pause(120);
          if ((await read()).theme!==theme || inner.documentElement.dataset.theme!==theme ||
              document.documentElement.dataset.theme!==theme) throw Error('Embedded theme '+theme);
        }
        const originalLanguage = (await read()).language;
        for (const language of ['en','fr','ko','ja','zh-Hant','zh-Hans',originalLanguage]) {
          field('language').click();
          inner.querySelector('#language-options [data-value="'+language+'"]').click();
          await pause(100);
          const area = inner.querySelector('.settings-sections');
          if ((await read()).language!==language || area.scrollWidth>area.clientWidth+1 ||
              field('tab-about').getBoundingClientRect().right>inner.body.clientWidth)
            throw Error('Embedded language '+language+' '+[area.clientWidth,area.scrollWidth]);
        }
        const width = field('language').offsetWidth;
        field('tab-network').click();
        const inputs = [...inner.querySelectorAll('#network-settings input[type=number]')];
        if(new Set(inputs.map(el=>[el.offsetLeft,el.offsetWidth].join())).size!==1 ||
           field('mode').offsetWidth!==width || field('proxy').offsetWidth!==width)
          throw Error('Network fields '+[width,field('mode').offsetWidth,field('proxy').offsetWidth,...inputs.map(el=>el.getBoundingClientRect().x)]);
        const proxy = field('proxy').getBoundingClientRect();
        const label = inner.querySelector('label[for=proxy]').getBoundingClientRect();
        const help = field('proxy').nextElementSibling.getBoundingClientRect();
        if(Math.abs(label.y+label.height/2-proxy.y-proxy.height/2)>1 ||
           help.top<proxy.bottom || help.left!==label.left || help.right!==proxy.right || help.height>22)
          throw Error('Proxy row '+JSON.stringify([label,proxy,help]));
        const back = field('inline-back').getBoundingClientRect();
        const detail=byId('record-detail');
        const wasHidden=detail.hidden;
        detail.hidden=false;
        for(const selector of ['', ' .back-chevron',' span:last-child']) {
          const original=getComputedStyle(document.querySelector('#record-back'+selector));
          const actual=inner.defaultView.getComputedStyle(inner.querySelector('#inline-back'+selector));
          for(const k of ['fontSize','fontFamily','fontWeight','lineHeight','color','opacity','gap','transform','borderLeftWidth']) {
            if(actual[k]!==original[k]) throw Error('Back style '+selector+' '+k+' '+actual[k]+' vs '+original[k]);
          }
        }
        detail.hidden=wasHidden;
        for (const prefix of ['cp','wp']) {
          field(prefix+'-open').click();
          await pause(120);
          const dialog = field('cp-dialog');
          let bottom=0;
          for(const key of ['source','url','bypass']) {
            const label=inner.querySelector('label[for=cp-'+key+']').getBoundingClientRect();
            const input=field('cp-'+key).getBoundingClientRect();
            if(Math.abs(label.y+label.height/2-input.y-input.height/2)>1 || input.width<200 || input.top<=bottom || label.right>input.left)
              throw Error('Proxy alignment '+prefix+' '+key+' '+JSON.stringify([label,input]));
            bottom=input.bottom;
          }
          const proxyBack = field('inline-back').getBoundingClientRect();
          const tabs = inner.querySelector('.settings-tabs').getBoundingClientRect();
          if(back.x!==proxyBack.x || back.y!==proxyBack.y || !tabs.height ||
             dialog.getBoundingClientRect().top<tabs.bottom || !inner.querySelector('footer').offsetHeight)
            throw Error('Proxy header or footer');
          if (!dialog.open || dialog.scrollWidth>dialog.clientWidth+1 || !field('cp-launch').offsetWidth)
            throw Error('Embedded proxy '+prefix+' '+[dialog.scrollWidth,dialog.clientWidth]);
          window.__METER_NEST__.emit('settings-back');
          if (dialog.open) throw Error('Embedded proxy back');
        }
        // Run the real list and task controls with synthetic accounts, without a login.
        field('inline-back').click();
        for(let i=0;i<60 && embedded();i++) await pause(50);
        byId('tab-accounts').click();
        for(let i=0;i<60 && !embedded()?.body?.dataset.ready;i++) await pause(50);
        inner = embedded();
        const port = inner.defaultView.__METER_NEST__;
        const invoke = port.invoke;
        const accounts = [[100,77],[57,63],[0,64],[100,0],[86,0],[null,80],[null,null]].map(([short,week],i)=>({
          id:'probe-'+i,email:'long-account-name-'+i+'@example.com',plan:i===5?'Pro':'Plus',active:i===0,
          subscriptionUntil:Date.now()+86400000,quota:{sampledAt:Date.now(),resetCredits:1,windows:
            [short,week].map((remainingPercent,j)=>({windowDurationMins:j?10080:300,remainingPercent,
              resetsAt:Date.now()/1000+5000})).filter(w=>w.remainingPercent!==null)}
        }));
        port.invoke = (command,args) => {
          const ready = value => inner.defaultView.Promise.resolve(value);
          if(command==='meternest_client_proxy' && args.action==='read') return ready({pid:123});
          if(command==='meternest_codex_accounts' && args.action==='list') return ready({accounts});
          if(command==='meternest_account_automation' && args.action==='read')
            return ready({email:accounts[4].email,config:{times:['06:00','11:02','16:05','21:06']},state:{},wake:{}});
          return invoke(command,args);
        };
        field('accounts-codex').click();
        await pause(100);
        const section = inner.querySelector('.settings-sections');
        const controls=()=>['.account-source','#accounts-codex-panel > .group-heading'].map(sel=>inner.querySelector(sel).getBoundingClientRect().y).join();
        const initial=controls();
        for(const key of ['refresh-codex-accounts','add-codex-account','inline-back']) {
          const style=inner.defaultView.getComputedStyle(field(key));
          if(style.outlineStyle!=='none' || style.boxShadow!=='none') throw Error('Unexpected button outline '+key);
        }
        if(field('refresh-codex-label').textContent.trim()!=='刷新' ||
          ['add-codex-account','add-workbuddy-account'].some(k=>field(k).textContent.trim()!=='添加'))
          throw Error('Account button labels');
        const readPosition = provider => {
          const r = field(provider+'-accounts-read').getBoundingClientRect();
          const summary = field(provider+'-accounts-summary');
          if (!r.width || summary.scrollWidth>summary.clientWidth+1) throw Error('Account summary layout '+provider);
          const label = summary.querySelector("span").getBoundingClientRect();
          if (inner.defaultView.getComputedStyle(summary.parentElement.querySelector("h2")).fontSize !== "13px" ||
              Math.abs(label.left-summary.getBoundingClientRect().left)>0.5) throw Error("Account heading alignment "+provider);
          return [r.right,r.top,label.left,label.top].join();
        };
        const codexReadPosition = readPosition('codex');
        if (field('saved-accounts-label').textContent !== '已添加账号 - 7' || field('codex-accounts-summary').textContent !== '总额度 237%') throw Error('Quota pool');
        const heading=field('saved-accounts-label').getBoundingClientRect();
        const actions=field('add-codex-account').getBoundingClientRect();
        if(!actions.height || actions.bottom>heading.top || actions.right>inner.body.clientWidth)
          throw Error('Account toolbar');
        const checkBorders = provider => {
          const list=field('saved-'+provider+'-accounts');
          const top=list.firstElementChild.getBoundingClientRect().top;
          const toolbar=list.parentElement.querySelector('.group-heading').getBoundingClientRect();
          const title=list.parentElement.querySelector('.account-group-title').getBoundingClientRect();
          if(top<toolbar.bottom || Math.abs(top-title.bottom-10)>0.5)
            throw Error('First card spacing '+provider+' '+[top,toolbar.bottom,title.bottom]);
          const borders=[...list.querySelectorAll('[data-sort-account]')].map(row=>{
            const style=inner.defaultView.getComputedStyle(row);
            if(style.borderTopWidth!=='1px' || style.borderTopStyle!=='solid') throw Error('Card border '+provider);
            return style.borderTopColor;
          });
          if(new Set(borders).size!==1) throw Error('Inconsistent borders '+provider);
        };
        checkBorders('codex');
        const checkActions = row => {
          const action=row.querySelector('.account-row-actions .codex-account-state');
          const moreButton=row.querySelector('.account-more');
          const more=moreButton.getBoundingClientRect();
          if(more.width!==24 || more.height!==24 || row.querySelector('.direct-switch') ||
              Math.abs(row.getBoundingClientRect().right-more.right-12)>1 || row.scrollWidth>row.clientWidth+1)
            throw Error('Account actions alignment');
          if(action) {
            const box=action.getBoundingClientRect();
            if(action.getAttribute('aria-label')!=='当前登录' || action.getAttribute('role')!=='img' ||
                box.width!==more.width || box.height!==more.height || Math.abs(box.y+box.height/2-more.y-more.height/2)>0.5 ||
                Math.abs(more.left-box.right-6)>0.5) throw Error('Current badge alignment');
            moreButton.click();
            if(inner.querySelector('.codex-account-menu:not([hidden]) :is([data-account-action=switch], [data-menu-action=switch-client], [data-menu-action=open-client])'))
              throw Error('Switch available for current account');
            moreButton.click();
          }
          const name=row.querySelector('.codex-account-name strong').getBoundingClientRect();
          if(Math.abs((name.top+name.bottom)/2-(more.top+more.bottom)/2)>1)
            throw Error('Account actions name alignment '+JSON.stringify([name,more]));
          const expiry=row.querySelector('.codex-account-meta:not([hidden]) span:not(.plan-badge)');
          const headerCenter=(name.top+(expiry?.getBoundingClientRect().bottom ?? name.bottom))/2;
          for(const selector of ['.account-drag-handle','.codex-account-icon']) {
            const item=row.querySelector(selector).getBoundingClientRect();
            if(Math.abs(item.top+item.height/2-headerCenter)>1)
              throw Error('Account header alignment '+selector+' '+JSON.stringify([item,headerCenter]));
          }
          return action;
        };
        const clickSwitch = row => {
          const anchor=row.querySelector('.account-more');
          anchor.click();
          const action=inner.querySelector('.codex-account-menu:not([hidden]) :is([data-account-action=switch], [data-menu-action=switch-client])');
          if(!action || action.textContent!=='切换账号' || !action.offsetHeight || action.disabled)
            throw Error('Missing switch menu item');
          const menu=action.parentElement.getBoundingClientRect();
          const trigger=anchor.getBoundingClientRect();
          if(menu.width!==120 || Math.abs(menu.right-trigger.right)>1)
            throw Error('Account menu width or alignment '+JSON.stringify([menu,trigger]));
          const style=inner.defaultView.getComputedStyle(action);
          if(style.boxShadow!=='none' || style.borderTopWidth!=='0px' || style.borderRadius!=='5px')
            throw Error('Switch menu style');
          action.click();
          return anchor;
        };
        const checkSwitchDialog = async (row,name)=>{
          checkActions(row);
          const anchor=clickSwitch(row);
          await pause(70);
          const modal=field('codex-account-confirm'), box=modal.querySelector('section').getBoundingClientRect();
          if(modal.hidden || field('codex-account-target').textContent!==name ||
             field('codex-account-accept').textContent!=='确认切换' || box.width!==300 ||
             Math.abs(box.left+box.width/2-inner.defaultView.innerWidth/2)>1 ||
             Math.abs(box.top+box.height/2-inner.defaultView.innerHeight/2)>1)
            throw Error('Account switch dialog '+JSON.stringify(box));
          for(const btn of modal.querySelectorAll('button')){
            const style=inner.defaultView.getComputedStyle(btn);
            if(btn.offsetHeight!==32 || style.boxShadow!=='none' || style.borderTopWidth!=='0px' ||
               style.outlineStyle!=='none' || style.borderRadius!=='7px') throw Error('Switch button '+btn.id);
          }
          field('codex-account-cancel').click();
          if(!modal.hidden || inner.activeElement!==anchor) throw Error('Cancel switch focus');
        };
        const codexRows=field('saved-codex-accounts').children;
        if(checkActions(codexRows[0]).textContent!=='✓' || codexRows[0].querySelector('.direct-switch'))
          throw Error('Current Codex account action');
        await checkSwitchDialog(codexRows[1],accounts[1].email);
        const listPort = port.invoke;
        let completeSwitch;
        port.invoke = (command,args) => command==='meternest_codex_accounts' && args.action==='switch'
          ? new inner.defaultView.Promise(resolve=>completeSwitch=resolve) : listPort(command,args);
        clickSwitch(codexRows[1]);
        await pause(80);
        field('codex-account-accept').click();
        await pause(50);
        window.__METER_NEST__.emit('codex-switch-progress',{stage:'switch'});
        const feedback=field('codex-account-status');
        if(!feedback.offsetHeight || !feedback.textContent.includes('正在切换')) throw Error('Codex switch progress');
        completeSwitch({accounts});
        await pause(70);
        if(!feedback.offsetHeight || !feedback.textContent.includes('已切换')) throw Error('Codex switch result');
        feedback.textContent='';
        port.invoke=listPort;
        const first=field('saved-codex-accounts').firstElementChild;
        const rect=sel=>first.querySelector(sel).getBoundingClientRect();
        const email=rect('.codex-account-name strong'),plan=rect('.plan-badge'),expiry=rect('.codex-account-meta span:not(.plan-badge)');
        const quotaTop=rect('.codex-account-quota-windows').top-first.getBoundingClientRect().top;
        if(Math.abs(quotaTop-58)>1) throw Error('Account header height '+quotaTop+JSON.stringify([email,expiry,rect('.account-row-actions')]));
        if(plan.x<email.right || plan.top>=email.bottom || expiry.top<email.bottom || expiry.height>18)
          throw Error('Plan layout '+JSON.stringify([email,plan,expiry]));
        const [a,b]=first.querySelectorAll('.codex-account-quota-details span:not(.reset-count)');
        if(!b || a.offsetTop!==b.offsetTop || a.offsetHeight>19 || b.offsetHeight>19)
          throw Error('Account times '+[a?.offsetHeight,b?.offsetHeight,first.innerText]);
        section.scrollTop = section.scrollHeight;
        await pause(80);
        if(controls()!==initial) throw Error('Account scroll '+initial+' -> '+controls());
        const verifyProgress = async (key,button) => {
          const message=field(key), previous=message.textContent;
          const footer=inner.querySelector('footer'), height=section.clientHeight;
          const card=field(button.startsWith('add-codex')?'codex-login':'workbuddy-login');
          card.hidden=false;
          const controls=[...card.querySelectorAll('.login-actions button')];
          const hidden=controls.map(b=>b.hidden);
          controls.forEach(b=>b.hidden=false);
          const first=controls[0].getBoundingClientRect();
          for(const btn of controls){
            const r=btn.getBoundingClientRect();
            if(!r.height || r.height!==first.height || r.top!==first.top || getComputedStyle(btn).boxShadow!=='none')
              throw Error('Login button alignment '+btn.id);
          }
          controls.forEach((b,i)=>b.hidden=hidden[i]);
          card.hidden=true;
          message.textContent='正在切换账号…';
          section.scrollTop=section.scrollHeight;
          await pause(60);
          const box=message.getBoundingClientRect(), view=section.getBoundingClientRect();
          if(!box.height || box.top<view.bottom-2 || box.bottom>inner.documentElement.clientHeight ||
             !footer.contains(message) || section.clientHeight!==height || getComputedStyle(field('version')).visibility!=='hidden' ||
             section.scrollWidth>section.clientWidth+1 || !message.contains(inner.elementFromPoint(box.x+8,box.y+box.height/2)))
            throw Error('Switch progress '+key+' '+JSON.stringify(box));
          message.textContent=previous;
          if(!previous && getComputedStyle(field('version')).visibility!=='visible') throw Error('Footer not restored');
          section.scrollTop=section.scrollHeight;
          await pause(50);
        };
        await verifyProgress('codex-account-status','add-codex-account');
        const position = section.scrollTop;
        const rows = inner.querySelectorAll('#saved-codex-accounts .account-more');
        if(rows.length!==accounts.length || !position || section.scrollWidth>section.clientWidth+1) throw Error('Embedded Codex list '+[rows.length,position,section.clientWidth,section.scrollWidth,field('codex-account-status').textContent]);
        rows[4].click();
        inner.querySelector('[data-account-action=automation]').click();
        await pause(100);
        if(!field('run-codex').offsetWidth || section.scrollWidth>section.clientWidth+1 || section.scrollTop)
          throw Error('Embedded Codex task '+[section.clientWidth,section.scrollWidth,section.scrollTop]);
        field('inline-back').click();
        await pause(100);
        if(field('codex-accounts-settings').hidden || Math.abs(section.scrollTop-position)>1)
          throw Error('Codex list position '+[position,section.scrollTop]);
        port.invoke = invoke;
        field('accounts-workbuddy').click();
        await pause(200);
        const wbFixture=await invoke('meternest_workbuddy_accounts',{action:'list'});
        window.__METER_NEST__.emit('meternest-workbuddy-accounts',{accounts:[{id:'wb-test',name:'Example',desktopSaved:true}]});
        window.__METER_NEST__.emit('meternest-workbuddy-accounts',{accounts:[
          {id:'wb-test',name:'Example',desktopSaved:true,at:Date.now(),balance:1000.25},
          {id:'wb-other',name:'Other',balance:20.5},{id:'wb-missing',name:'Missing'}]});
        await pause(60);
        if (field('workbuddy-accounts-count').textContent.trim() !== '- 3' || field('workbuddy-accounts-summary').textContent !== '总积分 1,020.75' ||
            readPosition('workbuddy') !== codexReadPosition) throw Error('WorkBuddy total or timestamp position');
        await checkSwitchDialog(field('saved-workbuddy-accounts').firstElementChild,'Example');
        const sendWork = payload => window.__METER_NEST__.emit('meternest-workbuddy-accounts',
          {accounts:[{id:'wb-test',name:'Example',active:true}], ...payload});
        sendWork({switching:true});
        const status = field('workbuddy-account-message');
        if (!status.offsetHeight || !status.textContent.includes('正在切换')) throw Error('WorkBuddy switch progress');
        sendWork({message:'账号已切换，可以打开 WorkBuddy。'});
        if (!status.offsetHeight || !status.textContent.includes('账号已切换')) throw Error('WorkBuddy switch result');
        if(checkActions(field('saved-workbuddy-accounts').firstElementChild).textContent!=='✓')
          throw Error('Current WorkBuddy action');
        status.textContent='';
        window.__METER_NEST__.emit('meternest-workbuddy-accounts',wbFixture);
        const more = inner.querySelector('#saved-workbuddy-accounts .account-more');
        if(!more) throw Error('Embedded WorkBuddy accounts missing');
        checkBorders('workbuddy');
        const workList=field('saved-workbuddy-accounts');
        const copies=Array.from({length:5},()=>workList.firstElementChild.cloneNode(true));
        workList.append(...copies);
        await verifyProgress('workbuddy-account-message','add-workbuddy-account');
        copies.forEach(row=>row.remove());
        section.scrollTop=0;
        more.click();
        inner.querySelector('[data-menu-action=task]').click();
        await pause(100);
        if(field('workbuddy-task-settings').hidden) throw Error('Embedded WorkBuddy task');
        window.__METER_NEST__.emit('settings-back');
        if(field('accounts-workbuddy-panel').hidden || !field('workbuddy-task-settings').hidden)
          throw Error('Embedded task back');
        field('inline-back').click();
        for(let i=0;i<40 && embedded();i++) await pause(50);
        if(embedded() || byId('overview-header').inert) throw Error('Embedded back');
        window.__METER_NEST__.emit('open-inline-settings','about');
        for(let i=0;i<60 && !embedded()?.body?.dataset.ready;i++) await pause(50);
        if(!embedded()?.body?.dataset.ready || embedded().getElementById('about-settings').hidden) throw Error('Reopen inline settings');
        window.__METER_NEST__.emit('settings-back');
        for(let i=0;i<40 && embedded();i++) await pause(50);
        if(embedded()) throw Error('Close reopened settings');
        const avatar = await new Promise(resolve => {
          const image = new Image();
          image.onload = () => resolve(image.naturalWidth === 400 && image.naturalHeight === 400);
          image.onerror = () => resolve(false);
          image.src = '../runtime/assets/tibo-sottiaux.png';
        });
        const ready = !!state && avatar && document.querySelectorAll('[role=tab]').length >= 2
          && getComputedStyle(document.querySelector('body')).marginTop === '0px'
          && getComputedStyle(document.querySelector('body')).borderTopLeftRadius === '20px';
        if (!ready) throw Error("Panel assets "+[avatar,document.querySelectorAll("[role=tab]").length,getComputedStyle(document.body).marginTop,getComputedStyle(document.body).borderTopLeftRadius]);
        const account = {status:'ready', identity:'local@example.com', buckets:[{id:'codex',
          primary:{windowDurationMins:300,remainingPercent:75},secondary:{windowDurationMins:10080,remainingPercent:68}}]};
        const headingPosition = (label, name) => {
          const [a,b] = [label,name].map(key=>byId(key).getBoundingClientRect());
          if (!a.width || !b.width || a.y!==b.y || a.height!==22 || b.height!==22)
            throw Error('Account text alignment '+JSON.stringify([a,b]));
          return [a.x,a.y,b.x,b.y].join(',');
        };
        if(document.querySelector('[id$="-account-picker"], [id$="-account-options"], #quota-switch, #points-switch'))
            throw Error('Obsolete preview controls');
        window.__METER_NEST__.emit('codex-monitor-updated',{...state,account});
        const codexPosition=headingPosition('account-title','identity');
        if(byId('identity').textContent!==account.identity || !byId('proxy-launch').offsetWidth || !byId('points-launch').hidden)
            throw Error('Codex local account or launch button');
        window.__METER_NEST__.emit('codex-monitor-updated',state);
        byId('tab-workbuddy').click();
        if(!byId('points-launch').offsetWidth || !byId('proxy-launch').hidden) throw Error('WorkBuddy launch button');
        if(headingPosition('workbuddy-title','workbuddy-identity')!==codexPosition) throw Error('Account alignment');
        // Enter account management from WorkBuddy in the next check.
        return true;
    "#).and_then(|_| verify(app, "panel", r#"
        const pause=ms=>new Promise(r=>setTimeout(r,ms));
        const embedded=()=>document.getElementById('inline-settings')?.contentDocument;
        const accounts=Array.from({length:5},(_,i)=>({id:'test-'+i,email:'test'+i+'@example.com'}));
        // The browser takes focus and destroys the settings document, not the login.
        const originalRequest=window.codexAccountRequest;
        let finishLogin, starts=0;
        const fakeAccounts=async ({action})=>{
          if(action==='add') {
            starts++;
            return new Promise(resolve=>{finishLogin=resolve});
          }
          if(action==='login-url') return 'https://example.com/auth';
          if(action==='refresh-all') return {accounts,staleAccounts:[accounts[2].email]};
          if(action==='cancel-login') { finishLogin({cancelled:true}); return true; }
          return {accounts};
        };
        window.codexAccountRequest=(target,args)=>originalRequest(target,args,fakeAccounts);
        const loginField=key=>embedded()?.getElementById(key);
        const waitLogin=async condition=>{
          for(let i=0;i<80;i++) { if(condition()) return; await pause(25); }
          throw Error('Login restore '+condition+' '+loginField('codex-account-status')?.textContent);
        };
        const enterAccounts=async()=>{
          document.getElementById('tab-accounts').click();
          await waitLogin(()=>embedded()?.body?.dataset.ready && loginField('saved-codex-accounts').childElementCount===5);
        };
        const leaveAccounts=async()=>{
          window.__METER_NEST__.emit('panel-hidden');
          await waitLogin(()=>!embedded());
        };
        if(document.getElementById('tab-workbuddy').getAttribute('aria-selected')!=='true')
          throw Error('Expected WorkBuddy overview');
        await enterAccounts();
        if(loginField('accounts-codex-panel').hidden || !loginField('accounts-workbuddy-panel').hidden)
          throw Error('Expected Codex accounts after WorkBuddy overview');
        loginField('accounts-workbuddy').click();
        if(loginField('accounts-workbuddy-panel').hidden) throw Error('Manual WorkBuddy selection');
        loginField('tab-codex').click();
        await waitLogin(()=>!embedded());
        await enterAccounts();
        if(loginField('accounts-codex-panel').hidden) throw Error('Expected Codex on re-entry');
        for(const cancel of [true,false]) {
          loginField('add-codex-account').click();
          await waitLogin(()=>starts===(cancel?1:2));
          await leaveAccounts();
          await enterAccounts();
          await waitLogin(()=>!loginField('codex-login').hidden && loginField('codex-login').textContent.includes('15') &&
            loginField('codex-login-url').value==='https://example.com/auth' &&
            loginField('add-codex-account').disabled && loginField('refresh-codex-accounts').disabled &&
            !loginField('cancel-codex-login').hidden && !loginField('cancel-codex-login').disabled &&
            loginField('retry-codex-accounts').hidden);
          if(cancel) loginField('cancel-codex-login').click();
          else finishLogin({accounts});
          await waitLogin(()=>loginField('codex-account-status').textContent.includes(cancel?'已取消':'登录成功') &&
            !loginField('add-codex-account').disabled && loginField('codex-login').hidden && !loginField('codex-login-url').value && loginField('cancel-codex-login').hidden);
        }
        loginField('add-codex-account').click();
        await waitLogin(()=>starts===3);
        await leaveAccounts();
        finishLogin({accounts});
        await pause(50);
        await enterAccounts();
        await waitLogin(()=>loginField('codex-account-status').textContent.includes('登录成功'));
        if(starts!==3) throw Error('Duplicate login after reopening');
        const work = extra=>window.__METER_NEST__.emit('meternest-workbuddy-accounts',{
          accounts:accounts.map(a=>({...a,name:a.email})),...extra
        });
        const status=()=>loginField('codex-account-status').textContent;
        const workStatus=()=>loginField('workbuddy-account-message').textContent;
        work({message:'已取消 WorkBuddy 登录。'});
        await pause(3800);
        if(status() || workStatus()) throw Error('Success notice did not expire');
        // The hidden WebView coalesces timers. Inspect exact delays and run the callbacks
        // in order to check that earlier notices cannot erase later ones.
        const win=embedded().defaultView, originalTimer=win.setTimeout, timers=[];
        win.setTimeout=function(fn,ms,...args){
          if(ms===3000 || ms===5000) return timers.push({fn,ms});
          return originalTimer.call(win,fn,ms,...args);
        };
        loginField('refresh-codex-accounts').click();
        await waitLogin(()=>status().includes(accounts[2].email));
        if(status().includes(accounts[1].email)) throw Error('Incorrect stale account');
        loginField('accounts-workbuddy').click();
        await pause(250);
        work({message:'test warning',warning:true});
        if(!status() || !workStatus()) throw Error('Missing warning '+[status(),workStatus()]);
        work({authorizing:true,url:'https://example.com/login'});
        work({authorizing:true,url:'https://example.com/login',message:'test warning',warning:true});
        work({message:'已取消 WorkBuddy 登录。'});
        if(String(timers.map(t=>t.ms))!=='5000,5000,5000,3000') throw Error('Notice delays '+timers.map(t=>t.ms));
        win.setTimeout=originalTimer;
        timers.slice(0,3).forEach(t=>t.fn());
        if(status() || !workStatus()) throw Error('Stale warning timer');
        timers[3].fn();
        if(workStatus()) throw Error('Cancellation notice still visible');
        work({authorizing:true,url:'https://example.com/login'});
        const area=embedded().querySelector('.settings-sections');
        area.scrollTop=area.scrollHeight;
        await pause(100);
        const card=loginField('workbuddy-login').getBoundingClientRect();
        if(!area.scrollTop || !card.height || card.top<loginField('add-workbuddy-account').getBoundingClientRect().bottom ||
           card.bottom>area.getBoundingClientRect().bottom || area.scrollWidth>area.clientWidth+1)
            throw Error('Login card clipped '+JSON.stringify(card));
        for(const key of ['reopen','copy','cancel']){
            const btn=loginField('workbuddy-login-'+key), r=btn.getBoundingClientRect();
            if(!btn.contains(embedded().elementFromPoint(r.x+r.width/2,r.y+r.height/2)))
                throw Error('Hidden WorkBuddy login action '+key);
        }
        await leaveAccounts();
        window.codexAccountRequest=originalRequest;
        return true;
    "#)).and_then(|_| verify(app, "panel", r#"
        globalThis.__METER_NEST__.emit('open-inline-settings','network');
        const frame = () => globalThis.document.getElementById('inline-settings');
        for(let i=0;i<60 && !frame()?.contentDocument?.body?.dataset.ready;i++) await new Promise(r=>setTimeout(r,50));
        const window = frame().contentWindow;
        const {document,Event,innerHeight,innerWidth} = window;

        const state = await window.__METER_NEST__.invoke('meternest_settings_read', {});
        const ordered = await window.__METER_NEST__.invoke('meternest_codex_account_order', {ids:[]});
        if (ordered !== null) throw Error('Codex account order was not accepted');
        const network = document.querySelector('#tab-network');
        network.click();
        const card = document.querySelector('#cp-card');
        const dialog = document.querySelector('#cp-dialog');
        const cp = () => window.__METER_NEST__.invoke('meternest_client_proxy',{action:'read'});
        const toggle = document.querySelector('#cp-enabled');
        if (toggle.disabled) return false;
        if ((await cp()).config.enabled) throw Error('Client proxy must default off');
        toggle.click();
        await new Promise(resolve => setTimeout(resolve, 100));
        if (!(await cp()).config.enabled) throw Error('Proxy toggle not saved');
        toggle.click();
        await new Promise(resolve => setTimeout(resolve, 100));
        if ((await cp()).config.enabled) throw Error('Proxy toggle not disabled');
        const wp = id => document.getElementById('wp-'+id);
        const readWork = () => window.__METER_NEST__.invoke('meternest_client_proxy',{action:'read',client:'workbuddy'});
        const field = key => document.getElementById('cp-'+key);
        const waitFor = async fn => {
          for(let i=0;i<150;i++) {
            if(await fn()) return;
            await new Promise(r=>setTimeout(r,20));
          }
          throw Error('WorkBuddy config timeout '+fn);
        };
        const area=document.querySelector('.settings-sections');
        if(area.scrollWidth>area.clientWidth+1)
          throw Error('Network overflow '+[area.clientHeight,area.scrollHeight,innerHeight]);
        if(wp('card').getBoundingClientRect().top < card.getBoundingClientRect().bottom ||
           wp('card').offsetHeight!==card.offsetHeight || (await readWork()).config.enabled) throw Error('WorkBuddy proxy card');
        wp('enabled').click();
        await waitFor(async()=> (await readWork()).config.enabled);
        wp('open').click();
        await waitFor(async()=> !(await readWork()).busy && !field('test').disabled);
        if(!dialog.open || !field('launch').offsetWidth || !wp('logo').offsetWidth || field('logo').offsetWidth ||
          ['running','match','port','test'].some(k=>!field(k).offsetWidth)) throw Error('WorkBuddy shared proxy dialog');
        const size=[dialog.offsetWidth,dialog.offsetHeight].join();
        field('source').click();
        if(!field('source-custom').offsetWidth) throw Error('WorkBuddy source picker');
        field('source-custom').click();
        await waitFor(()=> !field('url').disabled);
        for(const address of ['http://127.0.0.1:8765','']) {
          field('url').value=address;
          field('url').dispatchEvent(new Event('change'));
          await waitFor(async()=> (await readWork()).config.proxy===address);
          const saved=await readWork();
          if(saved.active!==!!address || !saved.config.enabled || (await cp()).config.enabled)
            throw Error('Independent WorkBuddy configuration');
          if(address) {
            field('test').click();
            await waitFor(async()=> typeof (await readWork()).port==='boolean');
          }
        }
        document.querySelector('#inline-back').click();
        wp('enabled').click();
        await waitFor(async()=> !(await readWork()).config.enabled);
        const before = [innerWidth,innerHeight].join();
        document.querySelector('#cp-open').click();
        if(size!==[dialog.offsetWidth,dialog.offsetHeight].join() || wp('logo').offsetWidth) throw Error('Proxy dialog mismatch '+size+' vs '+[dialog.offsetWidth,dialog.offsetHeight]);
        const shown = dialog.open && dialog.offsetWidth > 0 && dialog.scrollHeight <= dialog.clientHeight + 1;
        document.querySelector('#tab-general').click();
        {
        document.querySelector('#tab-general').click();
        const lock = document.querySelector('#lock-display');
        if (!lock.offsetWidth || lock.checked) throw Error('Lock display default or visibility');
        for(const enabled of [true,false]) {
            lock.click();
            await new Promise(resolve=>setTimeout(resolve,120));
            const saved = await window.__METER_NEST__.invoke('meternest_settings_read',{});
            if(saved.keepDisplayOnLock!==enabled || lock.checked!==enabled) throw Error('Lock display save');
        }
        document.querySelector('#tray-value').click();
        await new Promise(resolve => setTimeout(resolve, 100));
        const prefs = await window.__METER_NEST__.invoke('meternest_settings_read', {});
        if (!prefs.showTrayValue) throw Error('Switch did not save automatically');
        }
        {
        document.querySelector('#tab-network').click();
        const defaults = [...document.querySelectorAll('.refresh-inputs input')].map(el => el.value);
        if (defaults.join() !== '1,3,5,5,10,10') throw Error('Refresh defaults '+defaults);
        const interval = document.querySelector('#refresh-codex');
        interval.focus();
        interval.value = '2';
        interval.dispatchEvent(new Event('input', {bubbles:true}));
        interval.blur();
        await new Promise(resolve => setTimeout(resolve, 100));
        const prefs = await window.__METER_NEST__.invoke('meternest_settings_read', {});
        if (prefs.refreshMinutes.codex !== 2) throw Error('Interval did not save on blur');
        const inputs = [...document.querySelectorAll('.refresh-inputs input')];
        if (inputs.length !== 6 || inputs.some(el => !document.getElementById(el.getAttribute('aria-describedby'))?.textContent.trim()
            || el.offsetWidth !== interval.offsetWidth)) throw Error('Interval layout or descriptions');
        for (const [key, minutes] of [['codexList',7], ['workbuddyList',17]]) {
            const input = document.getElementById('refresh-'+key);
            if (input.disabled || input.value !== '5') throw Error('List interval default '+key);
            input.focus();
            input.value = String(minutes);
            input.dispatchEvent(new Event('input', {bubbles:true}));
            input.blur();
            await new Promise(resolve => setTimeout(resolve, 100));
        }
        const updated = (await window.__METER_NEST__.invoke('meternest_settings_read', {})).refreshMinutes;
        if (updated.codexList !== 7 || updated.workbuddyList !== 17 ||
            ['codex','workbuddy','models','feed'].some(key => updated[key] !== prefs.refreshMinutes[key]))
            throw Error('Independent account intervals');
        }
        {
        const interval = document.querySelector('#refresh-codex');
        interval.focus();
        interval.value = '0';
        interval.dispatchEvent(new Event('input', {bubbles:true}));
        interval.blur();
        if (!document.querySelector('#settings-message').open) throw Error('Validation message did not open');
        document.querySelector('#dismiss-settings-message').click();
        }
        if(dialog.open || !card.offsetHeight) throw Error('Proxy tab navigation');
        area.scrollTop=area.scrollHeight;
        globalThis.savedNetworkScroll=area.scrollTop;
        globalThis.savedSettingsDocument=document;
        wp('open').click();
        return shown && dialog.open && before === [innerWidth,innerHeight].join()
          && document.querySelectorAll('#network-settings input[type=number]').length === 6
          && typeof state.version === 'string' && network.getAttribute('aria-selected') === 'true';
    "#));
    let result = result.and_then(|_| {
        // Exercise the same dismissal callback as an external click without sending global input.
        let handle = app.core().ok_or("missing core")?;
        let (tx, rx) = mpsc::channel();
        handle.post_job(Box::new(|core| core.monitor.panel_visible = true));
        crate::macos::power::dismiss_panel(handle);
        handle.post_job(Box::new(move |core| {
            let hidden = !core.monitor.panel_visible && core.monitor.inline_settings;
            crate::monitor::on_tray_left_press(core);
            crate::monitor::on_tray_left_release(core);
            let _ = tx.send(hidden && core.monitor.panel_visible);
        }));
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(true) => verify(app, "panel", r#"
                const frame=document.getElementById('inline-settings');
                const doc=frame?.contentDocument;
                if(!doc || doc!==window.savedSettingsDocument || !doc.getElementById('cp-dialog').open ||
                  !doc.getElementById('wp-logo').offsetWidth) throw Error('Lost WorkBuddy proxy page on focus loss');
                doc.getElementById('inline-back').click();
                const network=doc.getElementById('network-settings');
                if(network.hidden || !window.savedNetworkScroll ||
                   Math.abs(doc.querySelector('.settings-sections').scrollTop-window.savedNetworkScroll)>1)
                    throw Error('Lost network scroll after proxy back');
                delete window.savedSettingsDocument;
                doc.getElementById('inline-back').click();
                for(let i=0;i<60 && document.getElementById('inline-settings');i++) await new Promise(r=>setTimeout(r,50));
                return !document.getElementById('inline-settings') && !document.getElementById('overview-header').inert;
            "#),
            _ => Err("Settings outside click did not dismiss panel".into()),
        }
    });
    let result = result.and_then(|_| {
        let handle = app.core().ok_or("missing core")?;
        handle.post_job(Box::new(crate::monitor::hide_panel));
        for (action, page) in [("tray-settings","general"),("tray-about","about")] {
            crate::handle_tray_action(app, action);
            let (tx, rx) = mpsc::channel();
            handle.post_job(Box::new(move |core| {
                let _ = tx.send(!core.monitor.panel_visible && core.monitor.pending_settings == Some(page));
            }));
            if rx.recv_timeout(Duration::from_secs(3)) != Ok(true) {
                return Err(format!("{action}: panel shown before settings ready"));
            }
            verify(app, "panel", &r#"
                const frame=()=>document.getElementById('inline-settings');
                for(let i=0;i<60 && !frame()?.dataset.painted;i++) await new Promise(r=>setTimeout(r,20));
                if(!frame()?.dataset.painted) throw Error('No painted frame for PAGE');
                return frame()?.style.visibility==='visible' && frame().contentDocument.getElementById('tab-PAGE').getAttribute('aria-selected')==='true';
            "#.replace("PAGE",page))?;
            let (alpha_tx, alpha_rx) = mpsc::channel();
            app.run_on_main_thread(move || {
                let _ = alpha_tx.send(crate::macos::panel::reveal_alphas());
            }).map_err(|err| err.to_string())?;
            if alpha_rx.recv_timeout(Duration::from_secs(2)) != Ok((Some(0.0), Some(1.0))) {
                return Err(format!("{action}: unexpected native panel opacity before or after paint"));
            }
            let (tx, rx) = mpsc::channel();
            handle.post_job(Box::new(move |core| {
                let _ = tx.send(core.monitor.panel_visible && core.monitor.pending_settings.is_none());
                crate::monitor::hide_panel(core);
            }));
            if rx.recv_timeout(Duration::from_secs(3)) != Ok(true) {
                return Err(format!("{action}: settings not revealed"));
            }
            verify(app, "panel", r#"
                for(let i=0;i<60 && document.getElementById('inline-settings');i++) await new Promise(r=>setTimeout(r,50));
                return !document.getElementById('inline-settings');
            "#)?;
        }
        for enabled in [true,false] {
            let (tx,rx) = mpsc::channel();
            handle.post_job(Box::new(move |core| {
                let mut prefs=core.prefs();
                prefs["enabledProviders"]=serde_json::json!({"codex":enabled,"workbuddy":!enabled});
                for key in ["showResetFeed","showWorkBuddyHistory","showTrayValue","openAtLogin","keepDisplayOnLock"] {
                    prefs[key]=serde_json::json!(enabled);
                }
                let _=tx.send(core.store.set("preferences",prefs).is_ok());
            }));
            if rx.recv_timeout(Duration::from_secs(2))!=Ok(true) { return Err("Switch fixture failed".into()); }
            verify(app,"panel",&r#"
                const values=await window.checkInitialSwitches();
                for(const [key,value] of Object.entries(values)) {
                    if(value!==(key==='source-workbuddy'?!EXPECTED:EXPECTED))
                        throw Error('Saved switch mismatch '+JSON.stringify(values));
                }
                const frame=document.getElementById('inline-settings');
                const reduced=matchMedia('(prefers-reduced-motion:reduce)').matches;
                // Exercise native checkbox clicks without invoking OS login or lock settings.
                const sources=frame.contentDocument.querySelectorAll('input[type=checkbox]');
                if(sources.length!==17) throw Error('Unexpected settings switch count '+sources.length);
                const host=frame.contentDocument.querySelector('#general-settings');
                const probes=Array.from(sources,source=>{
                    const el=source.cloneNode(false);
                    el.removeAttribute('id');
                    el.disabled=false;
                    el.checked=false;
                    el.style.cssText='position:absolute;left:-100px';
                    host.append(el);
                    const track=frame.contentWindow.getComputedStyle(el);
                    const thumb=frame.contentWindow.getComputedStyle(el,'::before');
                    const duration=reduced?'0s':'0.18s';
                    if(track.transitionDuration!==duration ||
                       thumb.transitionDuration!==duration ||
                       thumb.transitionTimingFunction!==track.transitionTimingFunction ||
                       (!reduced && (!track.transitionProperty.includes('background-color') ||
                                     !thumb.transitionProperty.includes('transform'))))
                        throw Error('Inconsistent switch motion '+source.id);
                    return el;
                });
                const wait=ms=>new Promise(resolve=>setTimeout(resolve,ms));
                for(const checked of [true,false]){
                    for(const el of probes) el.click();
                    await wait(55);
                    for(const el of probes){
                        el.click();
                        void el.offsetWidth;
                        el.click();
                        void el.offsetWidth;
                        // WebKit can suspend the animation clock in a hidden test panel.
                        for(const animation of el.getAnimations({subtree:true})) animation.finish();
                    }
                    await wait(250);
                    for(const el of probes){
                        const style=frame.contentWindow.getComputedStyle(el,'::before');
                        if(el.checked!==checked || new DOMMatrix(style.transform).m41!==(checked?14:0))
                            throw Error('Wrong switch endpoint '+[el.checked,checked,style.transform,el.getAnimations({subtree:true}).length]);
                    }
                }
                probes.forEach(el=>el.remove());
                frame.contentDocument.getElementById('inline-back').click();
                for(let i=0;i<60 && document.getElementById('inline-settings');i++) await new Promise(r=>setTimeout(r,50));
                return !document.getElementById('inline-settings');
            "#.replace("EXPECTED",if enabled {"true"} else {"false"}))?;
        }
        println!("PASS all seven settings switches on and off at first reveal");
        println!("PASS tray settings navigation and reveal order");
        Ok(())
    });
    match result {
        Ok(()) => {
            println!("Native panel and settings assets, IPC and controls passed");
            app.exit(0);
        }
        Err(error) => {
            eprintln!("{error}");
            app.exit(1);
        }
    }
}

fn verify(app: &AppHandle, label: &str, code: &str) -> Result<(), String> {
    let window = app
        .get_webview_window(label)
        .ok_or_else(|| format!("{label}: missing window"))?;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);
    let key = format!("__smoke_{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let script = format!(
        r#"
        if (!window.{key}) {{
            window.{key} = 'pending';
            (async () => {{ {code} }})().then(ok => {{
                window.{key} = ok ? 'passed' : 'not ready';
            }}, error => {{ window.{key} = 'error: ' + String(error); }});
        }}
        window.{key};
    "#
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut last = String::new();
    while Instant::now() < deadline {
        let (tx, rx) = mpsc::channel();
        window
            .on_window({
                let script = script.clone();
                move |host| {
                    host.webview
                        .evaluate_script_with_callback(&script, move |value| {
                            let _ = tx.send(value);
                        })
                        .map_err(super::failed)
                }
            })
            .map_err(|err| err.message)?;
        last = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
        let result = last.trim_matches('"');
        if result == "passed" {
            return Ok(());
        }
        if result.starts_with("error: ") {
            return Err(format!("{label}: {result}"));
        }
        if result == "not ready" {
            let _ = window.eval(format!("delete window.{key}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("{label}: native WebView test timed out ({last})"))
}

// Isolated native WebView regression checks for the four overview layouts.
pub fn layout_probe(app: &AppHandle) -> super::Result<()> {
    use serde_json::json;
    let scenario = std::env::var("MN_PROBE").unwrap_or_default();
    // scenario: (codex, workbuddy, feed, history, visible provider)
    let (codex, workbuddy, feed, history, provider) = match scenario.as_str() {
        "workbuddy-only" => (false, true, true, true, "workbuddy"),
        "a" | "codex-only" => (true, false, true, true, "codex"),
        "b" | "workbuddy" => (true, true, true, true, "workbuddy"),
        _ => (true, true, true, true, "codex"),
    };
    let mut store = crate::store::Store::in_memory();
    store.set("preferences", json!({
        "enabledProviders": {"codex": codex, "workbuddy": workbuddy},
        "showResetFeed": feed, "showWorkBuddyHistory": history, "theme": "fjord",
        "refreshMinutes": {"codex":1, "workbuddy":3, "feed":10, "models":30}
    }))?;
    let (mut core, receiver) = crate::build_core(app.clone(), false, store);
    let handle = core.handle.clone();
    app.set_core(handle.clone());
    core.ready = true;
    crate::desktop::install_tray(crate::tray_menu("zh-Hans")?)?;
    std::thread::spawn(move || crate::core::run_loop(core, receiver));
    handle.post_job(Box::new(move |core| {
        if !crate::windows::ensure_panel_window(core) {
            core.app.exit(2);
            return;
        }
        let state = &mut core.monitor.state;
        state["provider"] = json!(provider);
        state["account"] = json!({
            "status": "ready", "identity": "probe@example.com", "plan": "plus",
            "buckets": [{
                "primary": {"windowDurationMins": 300, "remainingPercent": 35, "resetsAt": "2026-12-22T08:00:00.000Z"},
                "secondary": {"windowDurationMins": 10080, "remainingPercent": 74, "resetsAt": "2026-12-27T08:00:00.000Z"}
            }]
        });
        state["updatedAt"] = json!("2026-12-21T07:39:39.000Z");
        state["records"] = json!([
            {"id": "r1", "title": "额度重置 · GPT-6.3 Astra", "stage": "completed", "stageLabel": "已完成",
             "publishedAt": "2026-12-20T06:21:00.000Z", "summary": "所有付费用户的 Codex 额度已重置。", "link": "https://codex-reset.pro/", "posts": [
                 {"role":"announce","at":"2026-12-19T12:00:00Z","translation":"额度即将重置。","text":"Reset scheduled."},
                 {"role":"complete","at":"2026-12-20T06:21:00Z","translation":"额度已重置。","text":"Reset complete."}
             ]},
        ]);
        // Public feed, 2026-12-29. Both events had only an announcement post.
        let feed = json!({"events": [
            {
                "id": "2137714741552595054", "tool": "codex", "type": "usage_reset",
                "title": "额度重置", "stage": "scheduled", "announcedAt": "2026-12-29T00:58:05Z",
                "forecast": {"at": "2026-12-30T08:00:00Z", "bound": "before"},
                "posts": [{"role": "announce", "at": "2026-12-29T00:58:05Z", "translation": "重置预告"}]
            },
            {
                "id": "2137685978311720999", "tool": "codex", "type": "usage_reset",
                "title": "额度重置 · 节日庆祝", "stage": "completed", "announcedAt": "2026-12-28T23:03:48Z",
                "completedAt": "2026-12-28T23:30:00Z",
                "posts": [{"role": "announce", "at": "2026-12-28T23:03:48Z", "translation": "重置预告"}]
            }
        ]});
        let html = format!(r#"<script id="reset-feed-data">{feed}</script>"#);
        let records = crate::monitor::data::parse_feed(&html, &crate::monitor::data::SOURCES[0]).unwrap();
        state["records"].as_array_mut().unwrap().extend(records);
        if !workbuddy {
            state["records"][0]["stage"] = json!("scheduled");
            state["records"][0]["forecast"] = json!({"at":"2026-12-30T08:00:00Z","bound":"around"});
            for record in state["records"].as_array_mut().unwrap().iter_mut().skip(1) {
                record["forecast"] = serde_json::Value::Null;
            }
        }
        state["feedUpdatedAt"] = json!("2026-12-21T07:39:39.000Z");
        state["workbuddy"] = json!({
            "loading": false, "error": "", "updatedAt": "2026-12-21T07:39:39.000Z",
            "account": {
                "status": "ready", "identity": "梦尔", "plan": "WorkBuddy", "balance": 3350.89,
                "creditDetails": vec![json!({"name":"平台奖励积分","total":100,"used":30,"remaining":70,"expiresAt":"2099-12-22T08:00:00Z"}); 3],
                "breakdown": {"base": 2790.0, "reward": 73.89, "purchased": 500.0, "bonus": 0, "other": 0}
            }
        });
        let app = core.app.clone();
        std::thread::spawn(move || {
            let expected = 664;
            let script = include_str!("layout_probe.js")
                .replace("EXPECTED_HEIGHT", &expected.to_string())
                .replace("EXPECTED_PROVIDER", provider)
                .replace("EXPECTED_SINGLE", if codex && workbuddy { "false" } else { "true" });
            match verify(&app, "panel", &script) {
                Ok(()) => {
                    println!("PASS {provider}: panel={expected} card=205 history=329 footer=34 gap=0, settings and source transition passed");
                    app.exit(0);
                }
                Err(error) => {
                    eprintln!("{provider}: {error}");
                    app.exit(1);
                }
            }
        });
    }));
    Ok(())
}
