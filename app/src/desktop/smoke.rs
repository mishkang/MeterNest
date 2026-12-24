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
        for(let i=0;i<60 && !byId('quota-account-options').hasAttribute('data-options');i++) await new Promise(r=>setTimeout(r,50));
        const pause = ms => new Promise(resolve => setTimeout(resolve,ms));
        const before = document.body.getBoundingClientRect();
        byId('open-settings').click();
        const embedded = () => byId('inline-settings')?.contentDocument;
        for(let i=0;i<60 && !embedded()?.body?.dataset.ready;i++) await pause(50);
        const inner = embedded();
        if (!inner?.body?.dataset.ready) throw Error('Embedded settings failed '+inner?.body?.innerText.slice(0,90));
        for (const page of ['general','network','codex-accounts','about']) {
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
        const port = inner.defaultView.__METER_NEST__;
        const invoke = port.invoke;
        const accounts = Array.from({length:5},(_,i)=>({
          id:'probe-'+i,email:'long-account-name-'+i+'@example.com',plan:'Plus',active:i===0,
          subscriptionUntil:Date.now()+86400000,quota:{resetCredits:1,windows:[{windowDurationMins:300,remainingPercent:53,resetsAt:Date.now()/1000+5000},{windowDurationMins:10080,remainingPercent:9,resetsAt:Date.now()/1000+8000}]}
        }));
        port.invoke = (command,args) => {
          const ready = value => inner.defaultView.Promise.resolve(value);
          if(command==='meternest_codex_accounts' && args.action==='list') return ready({accounts});
          if(command==='meternest_account_automation' && args.action==='read')
            return ready({email:accounts[4].email,config:{times:['06:00','11:02','16:05','21:06']},state:{},wake:{}});
          return invoke(command,args);
        };
        field('tab-codex-accounts').click();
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
        const heading=field('saved-accounts-label').getBoundingClientRect();
        const actions=inner.querySelector('.codex-list-actions').getBoundingClientRect();
        if(actions.x<heading.right || actions.top>=heading.bottom || actions.right>inner.body.clientWidth)
          throw Error('Account toolbar');
        const checkBorders = provider => {
          const list=field('saved-'+provider+'-accounts');
          const top=list.firstElementChild.getBoundingClientRect().top;
          const toolbar=list.parentElement.querySelector('.group-heading').getBoundingClientRect();
          if(top<toolbar.bottom+1) throw Error('First card covered '+provider+' '+[top,toolbar.bottom]);
          const borders=[...list.querySelectorAll('[data-sort-account]')].map(row=>{
            const style=inner.defaultView.getComputedStyle(row);
            if(style.borderTopWidth!=='1px' || style.borderTopStyle!=='solid') throw Error('Card border '+provider);
            return style.borderTopColor;
          });
          if(new Set(borders).size!==1) throw Error('Inconsistent borders '+provider);
        };
        checkBorders('codex');
        const first=field('saved-codex-accounts').firstElementChild;
        const rect=sel=>first.querySelector(sel).getBoundingClientRect();
        const email=rect('.codex-account-name strong'),plan=rect('.plan-badge'),expiry=rect('.codex-account-meta span:not(.plan-badge)');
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
          message.textContent='正在切换账号…';
          section.scrollTop=section.scrollHeight;
          await pause(60);
          const box=message.getBoundingClientRect(), view=section.getBoundingClientRect();
          if(!box.height || box.top<field(button).getBoundingClientRect().bottom || box.bottom>view.bottom ||
             section.scrollWidth>section.clientWidth+1 || !message.contains(inner.elementFromPoint(box.x+8,box.y+box.height/2)))
            throw Error('Switch progress '+key+' '+JSON.stringify(box));
          message.textContent=previous;
          section.scrollTop=section.scrollHeight;
          await pause(50);
        };
        await verifyProgress('codex-account-status','add-codex-account');
        const position = section.scrollTop;
        const rows = inner.querySelectorAll('#saved-codex-accounts .account-more');
        if(rows.length!==5 || !position || section.scrollWidth>section.clientWidth+1) throw Error('Embedded Codex list '+[rows.length,position,section.clientWidth,section.scrollWidth,field('codex-account-status').textContent]);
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
        const preview = {account:{...account,identity:'preview@example.com',buckets:[{primary:{windowDurationMins:300,remainingPercent:9}}]}};
        const checkCurrent = (rows, name) => {
          const badge = rows[1].querySelector('.picker-current');
          if (!badge?.offsetWidth || !badge.textContent || rows[0].querySelector('.picker-current') ||
              rows[1].querySelector('.picker-name').textContent !== name ||
              badge.getBoundingClientRect().right > rows[1].getBoundingClientRect().right)
            throw Error('Current login badge: '+name);
        };
        const sortKey = 'meternest-account-order:saved-codex-accounts';
        const headingPosition = (label, name) => {
          const [a,b] = [label,name].map(key=>byId(key).getBoundingClientRect());
          if (!a.width || !b.width || a.y!==b.y || a.height!==22 || b.height!==22)
            throw Error('Account text alignment '+JSON.stringify([a,b]));
          return [a.x,a.y,b.x,b.y].join(',');
        };
        let codexPosition;
        const checkShade = (dialog, open) => {
          const panel = document.body, shade = getComputedStyle(panel,'::after');
          if (!open) {
            if (shade.content !== 'none') throw Error('Switch shade left after closing');
            return;
          }
          const bounds = panel.getBoundingClientRect();
          if (shade.position !== 'absolute' || shade.content === 'none' ||
              shade.borderRadius !== getComputedStyle(panel).borderRadius ||
              parseFloat(shade.width) !== bounds.width || parseFloat(shade.height) !== bounds.height ||
              shade.left !== '0px' || shade.top !== '0px' ||
              getComputedStyle(dialog,'::backdrop').backgroundColor !== 'rgba(0, 0, 0, 0)')
            throw Error('Switch shade bounds '+[dialog.id,shade.width,shade.height,shade.borderRadius,
              bounds.width,bounds.height,getComputedStyle(dialog,'::backdrop').backgroundColor]);
        };
        const oldOrder = localStorage.getItem(sortKey);
        try {
        localStorage.setItem(sortKey, JSON.stringify(['two','one']));
        window.__METER_NEST__.emit('codex-monitor-updated',{...state,account,previewAccounts:[
          {id:'one',active:true,email:'local@example.com'},{id:'two',email:'preview@example.com',preview},
          {id:'three',email:'weekly@example.com',preview:{account:{...account,plan:'Pro',buckets:[{primary:{windowDurationMins:10080,remainingPercent:0}}]}}},
          {id:'four',email:'free@example.com',preview:{account:{...account,buckets:[{unlimitedWindowMins:[300],secondary:{windowDurationMins:10080,remainingPercent:20}}]}}},
          {id:'five',email:'missing@example.com'}]});
        codexPosition = headingPosition('account-title','identity');
        byId('quota-account-picker').click();
        const options = byId('quota-account-options').querySelectorAll('button');
        if(options.length!==5 || !options[1].textContent.includes('75%68%') ||
           !byId('quota-account-options').querySelector('.quota-columns').textContent.includes('1周') ||
           !options[2].textContent.endsWith('--0%') || !options[2].querySelector('.low') ||
           !options[3].textContent.endsWith('--20%') || options[3].querySelector('.low') ||
           !options[4].textContent.endsWith('----') ||
           !options[0].textContent.includes('9%--') || !options[0].querySelector('.low') ||
           !byId('quota-account-options').offsetWidth) throw Error('Invalid preview quota columns');
        checkCurrent(options,'local@example.com');
        options[2].click();
        const weeklyOnly = byId('usage').querySelectorAll('.quota');
        if(weeklyOnly.length!==2 || weeklyOnly[0].querySelector('strong').textContent!=='--' ||
           weeklyOnly[0].querySelector('.fill,.quota-time') || !weeklyOnly[1].textContent.includes('0%'))
            throw Error('Weekly-only Codex preview');
        byId('quota-account-picker').click();
        options[0].click();
        byId('quota-account-picker').click();
        checkCurrent(options,'local@example.com');
        if(options[0].getAttribute('aria-pressed')!=='true') throw Error('Preview selection');
        byId('quota-account-picker').click();
        if(byId('quota-switch').hidden || !byId('proxy-launch').hidden) throw Error('Missing switch action');
        byId('quota-switch').click();
        for(let i=0;i<40 && !byId('quota-dialog').open;i++) await new Promise(r=>setTimeout(r,50));
        if(!byId('quota-dialog').open || byId('quota-target').textContent!=='preview@example.com') throw Error('Target mismatch');
        checkShade(byId('quota-dialog'), true);
        for(const button of byId('quota-dialog').querySelectorAll('button')) {
          const style = getComputedStyle(button);
          if(button.offsetHeight!==32 || style.borderWidth!=='0px' || style.boxShadow!=='none' || style.outlineStyle!=='none')
            throw Error('Switch button border or height: '+button.id);
        }
        byId('quota-cancel').click();
        checkShade(byId('quota-dialog'), false);
        byId('quota-account-picker').click();
        options[1].click();
        if(byId('quota-dialog').open || byId('proxy-launch').hidden || !byId('quota-switch').hidden) throw Error('Preview reset failed');
        } finally {
          if(oldOrder===null) localStorage.removeItem(sortKey); else localStorage.setItem(sortKey,oldOrder);
        }
        window.__METER_NEST__.emit('codex-monitor-updated',state);
        byId('tab-workbuddy').click();
        const wbKey='meternest-account-order:saved-workbuddy-accounts', oldWb=localStorage.getItem(wbKey);
        try {
          localStorage.setItem(wbKey, JSON.stringify(['wb2','wb1']));
          window.__METER_NEST__.emit('codex-monitor-updated',{...state,workbuddyPreviews:[
            {id:'wb1',active:true,name:'First'},
            {id:'wb2',name:'Second',switchAction:'switch',preview:{account:{identity:'Second',balance:2929.13}}},
            {id:'wb3',name:'Third',switchAction:'import',preview:{account:{identity:'Third',balance:0}}},
            {id:'wb4',name:'Fourth',switchAction:'relogin'}]});
          if(!byId('points-launch').offsetWidth || !byId('proxy-launch').hidden) throw Error('WorkBuddy launch button');
          const wbPosition = headingPosition('workbuddy-title','workbuddy-identity');
          if(wbPosition!==codexPosition) throw Error('Account positions '+codexPosition+' vs '+wbPosition);
          byId('points-account-picker').click();
          const wb=byId('points-account-options').querySelectorAll('button');
          if(wb.length!==4 || wb[0].querySelector('.picker-name').textContent!=='Second' || wb[1].getAttribute('aria-pressed')!=='true') throw Error('WorkBuddy order');
          checkCurrent(wb,'First');
          const headings = byId('points-account-options').querySelectorAll('.points-columns span');
          if(headings.length!==2 || !headings[1].offsetWidth ||
            Math.abs(headings[1].getBoundingClientRect().right-wb[0].querySelector('.picker-balance').getBoundingClientRect().right)>1)
            throw Error('WorkBuddy points heading');
          if(!byId('points-switch').hidden || wb[0].querySelector('.picker-balance').textContent!=='2,929.13' ||
             !wb[2].querySelector('.low') || wb[3].querySelector('.picker-balance').textContent!=='--')
            throw Error('WorkBuddy balance formatting');
          for(const i of [0,2,3]) {
            wb[i].click();
            if(!byId('points-launch').hidden || !byId('points-switch').offsetWidth || !byId('quota-switch').hidden) throw Error('WorkBuddy switch entry');
            byId('points-switch').click();
            if(!byId('points-dialog').open || byId('points-target').textContent!==wb[i].querySelector('.picker-name').textContent ||
               byId('points-accept').offsetHeight!==32) throw Error('WorkBuddy confirmation');
            checkShade(byId('points-dialog'), true);
            byId('points-cancel').click();
            checkShade(byId('points-dialog'), false);
            byId('points-account-picker').click();
          }
          wb[1].click();
          if(!byId('points-switch').hidden) throw Error('WorkBuddy preview reset');
        } finally {
          if(oldWb===null) localStorage.removeItem(wbKey); else localStorage.setItem(wbKey,oldWb);
        }
        if(!byId('quota-switch').hidden || byId('points-account-options').querySelector('.quota-columns,.hours,.week')) {
            throw Error('Codex controls leaked into WorkBuddy');
        }
        byId('tab-codex').click();
        return true;
    "#).and_then(|_| verify(app, "panel", r#"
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
        const interval = document.querySelector('#refresh-codex');
        interval.focus();
        interval.value = '2';
        interval.dispatchEvent(new Event('input', {bubbles:true}));
        interval.blur();
        await new Promise(resolve => setTimeout(resolve, 100));
        const prefs = await window.__METER_NEST__.invoke('meternest_settings_read', {});
        if (prefs.refreshMinutes.codex !== 2) throw Error('Interval did not save on blur');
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
        wp('open').click();
        return shown && dialog.open && before === [innerWidth,innerHeight].join()
          && document.querySelectorAll('#network-settings input[type=number]').length === 4
          && typeof state.version === 'string' && network.getAttribute('aria-selected') === 'true';
    "#));
    let result = result.and_then(|_| {
        // Exercise the same dismissal callback as an external click without sending global input.
        let handle = app.core().ok_or("missing core")?;
        let (tx, rx) = mpsc::channel();
        handle.post_job(Box::new(|core| core.monitor.panel_visible = true));
        crate::macos::power::dismiss_panel(handle);
        handle.post_job(Box::new(move |core| {
            let _ = tx.send(!core.monitor.panel_visible);
        }));
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(true) => verify(app, "panel", r#"
                for(let i=0;i<60 && document.getElementById('inline-settings');i++) await new Promise(r=>setTimeout(r,50));
                window.__METER_NEST__.emit('codex-monitor-reset-expanded');
                return !document.getElementById('inline-settings') && !document.getElementById('overview-header').inert;
            "#),
            _ => Err("Settings outside click did not dismiss panel".into()),
        }
    });
    let result = result.and_then(|_| {
        let handle = app.core().ok_or("missing core")?;
        for (action, page) in [("tray-accounts","codex-accounts"),("tray-settings","general"),("tray-about","about")] {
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
        "showResetFeed": feed, "showWorkBuddyHistory": history, "theme": "fjord"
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
            {"id": "r2", "title": "额度重置 · GPT-6.3 Astra 发布", "stage": "completed", "stageLabel": "已完成",
             "publishedAt": "2026-12-12T12:09:00.000Z", "summary": "所有付费用户的 Codex 额度已重置。", "messages": []},
            {"id": "r3", "title": "额度重置", "stage": "completed", "stageLabel": "已完成",
             "publishedAt": "2026-12-03T15:47:00.000Z", "summary": "所有付费用户的 Codex 额度已重置。", "messages": []}
        ]);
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
            let expected = if codex && workbuddy { 664 } else { 614 };
            let script = include_str!("layout_probe.js")
                .replace("EXPECTED_HEIGHT", &expected.to_string())
                .replace("EXPECTED_PROVIDER", provider);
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
