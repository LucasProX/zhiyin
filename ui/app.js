'use strict';
const $=id=>document.getElementById(id);
const app=$('app'), bars=[...document.querySelectorAll('#wave i')];
const send=s=>window.ipc.postMessage(s);
let s={mode:'off',phase:'idle',key:5,engine:true,cable:false}, panel='', compact=false, demo=false, prevFocus, held=false;
const keyName=k=>k===119?'F8':'鼠标侧键 '+(k===6?'5':'4');
const prefersReduced=matchMedia('(prefers-reduced-motion:reduce)');
const phaseNames={opening:'正在打开麦克风',listening:'正在聆听',finishing:'正在收尾',thinking:'正在翻译',waiting:'等待游戏发言键',speaking:'正在发送'};
// Rust supplies the complete catalog once during sync. Older builds and
// visual fixtures only have the original languages.
let catalog=[
 {code:'zh',name:'中文',native:'普通话',example:'左边有两个人，我们一起过去。',system:true,installed:true},
 {code:'en',name:'英语',native:'English',example:"There are two people on the left. Let's go together.",system:true,installed:true,personal:true},
 {code:'es',name:'西班牙语',native:'Español',example:'Hay dos personas a la izquierda. Necesito ayuda.',personal:true},
 {code:'ru',name:'俄语',native:'Русский',example:'Я вижу двух человек слева. Мне нужна помощь.'}
];
let catalogIndex=new Map(catalog.map(row=>[row.code,row]));
const hasOutput=row=>!!row&&row.output!==false;
const needsSystem=row=>!!row?.system&&row.installed===false;
function applyCatalog(rows){
 if(!Array.isArray(rows)||!rows.length)return;
 const next=new Map(rows.map(row=>[row.code,row]));
 if(!next.has('zh')||!next.has('en'))return;
 catalog=[...next.values()];catalogIndex=next;
}
function languages(state=s){
 const from=state.universal&&catalogIndex.has(state.from)?state.from:'zh';
 const to=state.universal&&hasOutput(catalogIndex.get(state.to))&&state.to!==from?state.to:from==='zh'?'en':'zh';
 const input=catalogIndex.get(from), output=catalogIndex.get(to);
 return {from,to,source:input.name,target:output.name,example:input.example,
  canSwap:hasOutput(input)&&output.input!==false,canDemo:!!input.example&&!needsSystem(input),
  canMatch:!!output.personal,baseVoice:output.system||to==='en'||to==='zh'?'系统音色':'默认音色',
  previewName:output.personal?output.name:'英语',callouts:from==='zh'&&to==='en'};
}
function languageLocked(){return !s.universal||s.phase!=='idle'||!!s.pack||!!panel||compact}
function requestCurrentIfNeeded(){
 const {from,to}=languages();
 if(!s.universal||(!s.missing?.includes(to)&&!needsSystem(catalogIndex.get(to))))return false;
 if(!s.pack)send('languages:'+from+':'+to);
 return true;
}
function setLanguages(from,to){
 if(languageLocked()||from===to||!catalogIndex.has(from)||!hasOutput(catalogIndex.get(to)))return;
 send('languages:'+from+':'+to);
}
const picker=$('languageDialog'),search=$('languageSearch'),list=$('languageList');
let pickingTarget=false,onlyPersonal=false,pickerStamp='';
function openLanguages(target){
 if(languageLocked()||picker.open)return;
 pickingTarget=target;onlyPersonal=false;search.value='';pickerStamp='';
 $('languageTitle').textContent=target?'译成什么语言':'你说什么语言';
 $('languageFilter').hidden=!target;
 renderLanguageList();
 picker.showModal();
 search.focus({preventScroll:true});
}
function chooseLanguage(code){
 const {from,to,canSwap}=languages();
 if(!picker.open||languageLocked())return;
 if((!pickingTarget&&code===to&&!canSwap)||(pickingTarget&&code===from&&!canSwap))return;
 picker.close();
 if(pickingTarget){
  if(code===to&&!s.missing?.includes(code)&&!needsSystem(catalogIndex.get(code)))return;
  setLanguages(code===from?to:from,code);
 }else if(code!==from)setLanguages(code,code===to?from:to);
}
function languageDetail(text,tone='',icon=''){
 const detail=document.createElement('span');
 detail.className='languageDetail '+tone;
 if(icon){
  const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');
  svg.setAttribute('aria-hidden','true');
  const use=document.createElementNS(svg.namespaceURI,'use');
  use.setAttribute('href','#'+icon);svg.append(use);detail.append(svg);
 }
 detail.append(text);return detail;
}
function languageRow(row,current,blocked){
 const btn=document.createElement('button'),name=document.createElement('span');
 const title=document.createElement('strong'),native=document.createElement('small'),details=document.createElement('span');
 const selected=row.code===current;
 btn.type='button';btn.className='languageOption';btn.dataset.code=row.code;
 btn.setAttribute('aria-pressed',selected);btn.disabled=blocked;
 title.textContent=row.name;native.textContent=row.native||row.code;
 native.lang=row.code;native.dir='auto';name.className='languageName';name.append(title,native);
 details.className='languageDetails';
 if(pickingTarget){
  const matchMissing=row.personal&&s.missingPersonal?.includes(row.code);
  const text=matchMissing?'支持本人音色 · 待下载':row.personal?'支持本人音色':'不支持本人音色';
  details.append(languageDetail(text,row.personal?'matched':'',row.personal?'voiceIcon':''));
  if(needsSystem(row))details.append(languageDetail('缺 Windows 语音','required'));
  else if(s.missing?.includes(row.code))details.append(languageDetail('需下载','fetch','download'));
  else if(selected)details.append(languageDetail('已选择','current','check'));
  else details.append(languageDetail(matchMissing?'默认音色可用':'已就绪'));
 }else{
  if(blocked)details.append(languageDetail('请先更换目标语言'));
  else if(selected)details.append(languageDetail('已选择','current','check'));
  if(!hasOutput(row))details.append(languageDetail('仅支持输入'));
 }
 btn.append(name,details);
 btn.title=[row.name,row.native,...Array.from(details.children,el=>el.textContent)].filter(Boolean).join(' · ');
 btn.onclick=()=>chooseLanguage(row.code);
 return btn;
}
function normalizeSearch(text){return text.toLowerCase().normalize('NFD').replace(/\p{M}/gu,'').trim()}
function renderLanguageList(){
 const {from,to,canSwap}=languages(),current=pickingTarget?to:from;
 const query=normalizeSearch(search.value);
 const stamp=JSON.stringify([pickingTarget,onlyPersonal,query,from,to,s.missing,s.missingPersonal,catalog.map(row=>[row.code,row.installed,row.personal,row.output])]);
 if(stamp===pickerStamp)return;
 pickerStamp=stamp;
 $('languageFilter').setAttribute('aria-pressed',onlyPersonal);
 const rows=catalog.filter(row=>(pickingTarget?hasOutput(row):row.input!==false)&&(!onlyPersonal||row.personal)&&
   (!query||normalizeSearch([row.name,row.native,row.code].join(' ')).includes(query)));
 // Prefer an exact code/name so Enter picks French for "fr", even if
 // another language also happens to contain those two letters.
 const pos=rows.findIndex(row=>query?[row.code,row.native,row.name].some(value=>value&&normalizeSearch(value)===query):row.code===current);
 if(pos>0)rows.unshift(rows.splice(pos,1)[0]);
 const focused=document.activeElement?.dataset?.code;
 list.replaceChildren(...rows.map(row=>languageRow(row,current,(pickingTarget?row.code===from:row.code===to)&&!canSwap)));
 list.scrollTop=0;list.hidden=!rows.length;
 $('languageEmpty').hidden=!!rows.length;
 $('languageCount').textContent=rows.length+' 种'+(pickingTarget?'目标语言':'输入语言');
 if(focused){
  const active=Array.from(list.children).find(el=>el.dataset.code===focused);
  (active||search).focus({preventScroll:true});
 }
}
$('languageFrom').onclick=()=>openLanguages(false);
$('languageTo').onclick=()=>openLanguages(true);
$('languageClose').onclick=()=>picker.close();
$('languageFilter').onclick=()=>{onlyPersonal=!onlyPersonal;renderLanguageList()};
$('languageReset').onclick=()=>{onlyPersonal=false;search.value='';renderLanguageList();search.focus()};
search.oninput=renderLanguageList;
picker.onclick=e=>{
 if(e.target!==picker)return;
 const r=picker.getBoundingClientRect();
 if(e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom)picker.close();
};
picker.onkeydown=e=>{
 if(e.isComposing||e.altKey||e.ctrlKey||e.metaKey)return;
 if(e.key==='Escape'){e.stopPropagation();return}
 const rows=[...list.querySelectorAll('button:enabled')];
 const i=rows.indexOf(document.activeElement);
 if(e.key==='Enter'&&document.activeElement===search&&rows.length){
  e.preventDefault();rows[0].click();return;
 }
 if(!['ArrowUp','ArrowDown'].includes(e.key)||!rows.length)return;
 e.preventDefault();
 if(e.key==='ArrowUp'&&i===0)search.focus();
 else rows[i<0?(e.key==='ArrowUp'?rows.length-1:0):Math.min(rows.length-1,i+(e.key==='ArrowUp'?-1:1))].focus();
};
$('swapLanguages').onclick=()=>{const {from,to,canSwap}=languages();if(canSwap)setLanguages(to,from)};
$('packCurrent').onclick=()=>{const {from,to}=languages();setLanguages(from,to)};
function renderLanguages(){
 const {source,target,canMatch,canSwap}=languages();
 const locked=languageLocked();
 if(locked&&picker.open)picker.close();
 $('languages').hidden=$('miniPair').hidden=!s.universal;
 $('fixedPair').hidden=!!s.universal;
 app.classList.toggle('packVoice',!canMatch);
 if(!s.universal)return;
 $('miniPair').textContent=$('miniPair').title=source+' → '+target;
 for(const [button,name] of [[$('languageFrom'),source],[$('languageTo'),target]]){
  button.title=(button.id==='languageFrom'?'说':'译成')+name+' · 点击选择';
  const value=button.querySelector('strong');
  if(value.textContent!==name)value.textContent=name;
  button.classList.toggle('wide',name.length>5);
  button.disabled=locked;
 }
 $('swapLanguages').disabled=locked||!canSwap;
 $('swapLanguages').title=!canSwap?source+'仅支持输入，无法交换方向':locked?'本句结束后可切换方向':'交换方向 · '+target+' → '+source;
 $('swapLanguages').setAttribute('aria-label',$('swapLanguages').title);
 if(picker.open)renderLanguageList();
}
const packDialog=$('packDialog');
let expandingForPack=false;
function renderPack(){
 const pack=s.universal&&s.pack;
 if(!pack){
  expandingForPack=false;
  if(packDialog.open)packDialog.close();
  return;
 }
 if(compact){
  if(!expandingForPack){expandingForPack=true;send('compact')}
  return;
 }
 expandingForPack=false;
 const {phase,title,parts,mb,message}=pack;
 const loading=phase==='loading', ready=phase==='ready', failed=phase==='failed', system=phase==='system';
 const blocked=s.phase!=='idle';
 const pct=Math.min(100,Math.max(0,Math.round(Number(pack.pct)||0)));
 packDialog.dataset.state=phase;
 $('packTitle').textContent=title;
 const completion=pack.demo?'已安装，请返回试听页播放例句。':blocked?'已安装，发言或设备操作结束后即可切换。':'已安装，现在可以离线使用。';
 $('packHint').textContent=system?(message||'请先在 Windows 设置中添加对应语音，返回后重新检测。'):ready?completion:
    failed?'安装未完成，当前设置已保留。':
    loading?(pct===100?'正在校验和安装…':'正在下载，安装后可离线使用。'):
    pack.demo?'示例需要'+languages().source+'发音。直接按住说话无需下载这份语音。':
    pack.callouts?'可选组件，用于识别中文游戏报点。下载后自动开启。':
    pack.personal?'可选组件，可用你的样音合成译音。使用默认音色无需下载。':
    pack.shared?'所有输入语言共用一份识别模型，只需下载一次。下载后可离线翻译。':
    '只下载当前语言缺少的组件，其他模型可以继续使用。';
 const details=Array.isArray(pack.details)?pack.details:[];
 const lines=details.length>1?details.map(item=>item.name+'  ·  '+item.mb+' MB').join('\n'):parts;
 if($('packParts').textContent!==lines)$('packParts').textContent=lines;
 $('packFiles').hidden=!parts||system;
 $('packIcon').setAttribute('href',system?'#gear':'#download');
 $('packSettingsClose').hidden=!system;
 $('packSize').textContent=ready?'已安装':'约 '+mb+' MB';
 $('packProgress').hidden=!loading;
 $('packBar').value=pct;
 $('packPercent').textContent=pct+'%';
 $('packMessage').hidden=system||!message;
 if($('packMessage').textContent!==(message||''))$('packMessage').textContent=message||'';
 $('packCancel').textContent=system?'重新检测':loading?'取消下载':ready?(pack.demo?'关闭':'稍后切换'):failed?'取消':'稍后再说';
 $('packCancel').disabled=system&&!!blocked;
 $('packInstall').hidden=loading;
 $('packInstall').disabled=loading||!!blocked;
 $('packInstall').textContent=system?'打开语音设置':ready?(pack.demo?'返回试听':'立即切换'):failed?'重试':'下载并安装';
 if(!packDialog.open)packDialog.showModal();
 if(loading&&document.activeElement!==$('packCancel'))$('packCancel').focus({preventScroll:true});
}
$('packInstall').onclick=()=>{
 if(!s.pack||$('packInstall').disabled)return;
 if(s.pack.phase==='system'){send('pack:settings');return}
 $('packInstall').disabled=true;
 send(s.pack.phase==='ready'?'pack:apply':'pack:install');
};
$('packCancel').onclick=()=>send(s.pack?.phase==='system'?'pack:retry':'pack:cancel');
$('packSettingsClose').onclick=()=>send('pack:cancel');
packDialog.oncancel=e=>{e.preventDefault();send('pack:cancel')};
bars.forEach((b,i)=>b.style.setProperty('--d',(-.15*(i%5))+'s'));
function resize(){app.style.transform='scale('+Math.min(innerWidth/(compact?346:428),innerHeight/(compact?100:640))+')'}
window.addEventListener('resize',resize);
window.mini=value=>{compact=value;app.classList.toggle('compact',value);resize();renderLanguages();if(s.pack)renderPack()};
resize();

function draw(){
 const canvas=$('ribbons'), ctx=canvas.getContext('2d');
 const W=388, H=158;
 ctx.scale(2,2);
 // Warm architectural ink-and-terracotta harmonic ribbons across the studio stage.
 const threads=[
   [[0,'#d9a28c'],[.28,'#d97757'],[.50,'#c96442'],[.74,'#d97757'],[1,'#d9a28c']],
   [[0,'#c6c1b6'],[.32,'#b89583'],[.52,'#c97b5d'],[.75,'#b89583'],[1,'#c6c1b6']]
 ];
 const inks=threads.map(cols=>{const g=ctx.createLinearGradient(0,0,W,0);for(const [p,c] of cols)g.addColorStop(p,c);return g});
 let prev=0, t=0;
 function paint(now){
  if(now && (now-prev<34||document.hidden||compact||panel||s.pack||picker.open)){requestAnimationFrame(paint);return}
  const dt=prev?Math.min(80,now-prev):0;
  prev=now;
  const active=s.mode==='global'||s.phase!=='idle';
  const speed=s.phase==='thinking'||s.phase==='speaking'?.00135:active?.00072:.00038;
  t+=dt*speed;
  const cy=H*.57;
  ctx.clearRect(0,0,W,H);
  // Subtle console reference axis & ticks
  ctx.strokeStyle='rgba(31,30,29,0.06)';
  ctx.lineWidth=1;
  ctx.beginPath();ctx.moveTo(16,cy);ctx.lineTo(W-16,cy);ctx.stroke();
  for(let x=24;x<=W-24;x+=16){
   const major=x%64===24;
   ctx.beginPath();ctx.moveTo(x,cy-(major?4:2));ctx.lineTo(x,cy+(major?4:2));ctx.stroke();
  }
  const ampScale=s.phase!=='idle'?1.28:active?1.05:.76;
  for(let layer=0;layer<2;layer++){
   const phase=t*(layer===1?-1:1)+layer*1.9;
   const lines=layer===0?14:9;
   for(let j=0;j<lines;j++){
    const a=j/(lines-1), k=a-.5;
    ctx.beginPath();
    for(let x=0;x<=W;x+=6){
     const u=x/W;
     const env=Math.sin(Math.PI*u);
     const spread=(12+22*env*ampScale)*k;
     const wave=Math.sin(u*10.5+phase+k*2.4)*11*env*ampScale+Math.sin(u*19-phase*.75+layer)*3.5*env;
     const y=cy+wave+spread;
     if(x===0)ctx.moveTo(x,y);else ctx.lineTo(x,y);
    }
    ctx.lineWidth=j===0||j===lines-1?.85:.58;
    ctx.globalAlpha=(active?.22:.14)+(.22*Math.pow(Math.abs(2*a-1),1.6))*(layer===0?1:.65);
    ctx.strokeStyle=inks[layer];
    ctx.stroke();
   }
  }
  ctx.globalAlpha=1;
  if(!prefersReduced.matches)requestAnimationFrame(paint);
 }
 paint(0);
}
draw();
function show(name) {
 if(!['keys','prefs','setup','test','live','output','enroll'].includes(name))return;
 if(name==='test'&&s.mode==='off'&&requestCurrentIfNeeded())return;
 if(!panel)prevFocus=document.activeElement;
 if(panel==='test'&&name!=='test'&&name!=='enroll')send('stop');
 if(compact)send('compact');
 panel=name; $('sheet').scrollTop=0; $('sheet').hidden=$('veil').hidden=false;
 $('sheetTitle').textContent={keys:'发言按键',prefs:'偏好设置',setup:'连接虚拟麦克风',test:'本机试听',live:'麦克风状态',output:'语音与发言',enroll:'我的音色'}[name];
 for(const el of document.querySelectorAll('.pane'))el.hidden=el.id!==name;
 for(const id of ['titlebar','caption','controls','mini','packCurrent'])$(id).inert=true;
 if(document.activeElement===document.body)$('back').focus({preventScroll:true});
 if(name==='test'){demo=false;if(s.mode!=='test')send('trial')}
 render();
}
function dismiss(){
 if(!panel)return;
 if(panel==='enroll'&&s.enrolling){send('profile:close');return}
 if(panel==='test'){held=false;send('stop')}
 panel=''; $('sheet').hidden=$('veil').hidden=true;
 for(const id of ['titlebar','caption','controls','mini','packCurrent'])$(id).inert=false;
 renderLanguages();
 if(prevFocus)prevFocus.focus({preventScroll:true});
}
// The cable is selected in the receiving app. zhiyin never offers a
// Windows device picker and only reports active recording sessions.
let cablePending=false, cableChecking=false, cableStopped=false, cableChecked=false;
function startCable(){
 if(cablePending||s.mode==='global')return;
 if(requestCurrentIfNeeded())return;
 cablePending=true;cableStopped=false;cableChecked=false;
 show('setup');
 send('enable');
}
function stopCable(){
 cableStopped=true;cablePending=false;
 send('stop');
}
function cableName(){
 return (s.cableName||'').trim()||'CABLE Output (VB-Audio Virtual Cable)';
}
function renderCable(live,clients,bypass,gameKey){
 if(panel!=='setup')return;
 const missing=!live&&!s.cable&&!cablePending;
 const failure=!live&&!cablePending&&(s.portError||s.error);
 const action=$('cableAction');
 const needsSwitch=live&&!clients.length&&bypass.length>0;
 const status=needsSwitch?'warn':live?'on':cablePending||cableChecking?'pending':missing||failure?'warn':'off';
 $('cableBanner').dataset.status=status;
 $('cableIcon').setAttribute('href',live&&!needsSwitch?'#check':'#mic');
 $('cableTitle').textContent=needsSwitch?'翻译已开启，请切换输入':live?'翻译已开启':cableChecking?'正在检测 VB-CABLE':cablePending?'正在开启翻译':missing?'请先安装或检查 VB-CABLE':failure?'翻译未开启':'虚拟麦克风已就绪';
 $('cableHint').textContent=live?(s.checkError?'暂时无法确认录音应用':clients.length?clients.join('、')+' 正在用虚拟麦克风':bypass.length?bypass.join('、')+' 仍在用其他麦克风':'等待应用使用虚拟麦克风'):
  cablePending||cableChecking?'正在连接本机音频设备…':failure|| (missing?(cableChecked?'仍未检测到设备，请确认已安装并重启电脑。':'在其他应用中发送译音需要虚拟麦克风。'):'已检测到 VB-CABLE，开启后即可使用。');
 $('cableSteps').hidden=missing;
 $('cableMissing').hidden=!missing;
 const name=cableName(), match=name.match(/^(.+?)\s*[(（]([^()（）]+)[）)]$/);
 $('cableDevice').textContent=match?match[1]:name;
 $('cableBrand').textContent=match?match[2]:/VB-Audio/i.test(name)?'':'VB-Audio Virtual Cable';
 $('cableBrand').hidden=!$('cableBrand').textContent;
 $('cableCard').title=name;
 $('cableKey').textContent='按住 '+keyName(s.key)+' 说话，松开后'+(gameKey?'按住 '+gameKey+' 发送译音':'发送译音');
 $('cableDetail').textContent=missing?'知音不会自动安装驱动，也不会更改系统默认设备。':'平时保持知音开启即可传原声。关闭或退出后，请在应用中切回原麦克风。';
 action.disabled=cablePending||cableChecking;
 action.textContent=live?'知道了':cablePending?'正在开启…':missing?'前往 VB-CABLE 官网':failure?'重试开启':'开启翻译';
 $('cableOptions').hidden=live||cablePending;
 $('cableRefresh').disabled=cableChecking;
 $('cableRefresh').textContent=cableChecking?'正在检测…':'重新检测';
 $('local').disabled=cableChecking;
}

// The switch is a preference. Only the selected audio from the worker can
// identify the voice used for this utterance, including an automatic fallback.
function voiceFeedback(state){
 const {stage,source,reason,demo:example}=state.voice||{};
 const past=state.phase==='idle', which=past?'上句':'本句';
 const {canMatch,target,baseVoice}=languages(state);
 if(!canMatch){
  if(state.error&&state.mode!=='off')return {text:'本句未完成',tone:'warn'};
  if(stage==='ready')return {text:past?'上句使用了'+target+'语音包':state.phase==='speaking'?(state.mode==='test'?'正在播放':'正在发送')+target:'已合成'+target,short:which+target};
  if(stage==='system'||stage==='local')return {text:'正在合成'+target,tone:'busy',short:'正在合成'+target};
  if(state.phase==='thinking')return {text:'正在翻译成'+target,tone:'busy'};
  if(state.missing?.includes(state.to))return {text:target+'语言包待下载'};
  return {text:'译成'+target+'时直接使用'+baseVoice};
 }
 if(stage==='ready'){
  if(source==='fallback')return {text:which+'改用'+baseVoice+(reason?' · '+reason:''),tone:'warn',short:which+'改用'+baseVoice};
  const name={personal:'本人音色',system:baseVoice,local:baseVoice}[source];
  if(name){
   const prefix=past?'上句使用了':state.phase==='speaking'?(state.mode==='test'?'正在播放 · ':'正在发送 · '):'已合成 · ';
   return {text:prefix+name,tone:source==='personal'?'matched':'',short:which+name};
  }
 }
 if(stage==='switching')return {text:'正改用'+baseVoice+(reason?' · '+reason:''),tone:'warn',short:'正改用'+baseVoice};
 const work={matching:'正在合成本人音色',system:'正在合成'+baseVoice,local:'正在合成'+baseVoice}[stage];
 if(work)return {text:work,tone:'busy',short:work};
 if(!state.personalReady)return state.personalDownload?{text:'下载'+target+'本人音色'}:{text:'音色组件缺失 · 请修复安装',tone:'warn'};
 if(state.error&&state.mode!=='off')return {text:'本句未完成',tone:'warn'};
 if(state.phase==='thinking')return {text:example?'正在翻译内置示例':'正在翻译，尚未合成',tone:'busy'};
 if(state.profileInvalid)return {text:'样音无法读取 · 点此重录',tone:'warn'};
 if(!state.profileMs)return {text:'点此录制样音 · 当前用'+baseVoice};
 if(!state.personal)return {text:'已关闭 · 使用'+baseVoice};
 if(state.phase==='listening')return {text:'正在采集本句声音',tone:'busy'};
 return {text:state.mode==='test'?'已加载样音 · 可直接试听例句':'已开启 · 使用已保存的样音'};
}
const voiceControls=[['voiceSwitch','voiceStatus'],['trialVoiceSwitch','trialVoiceStatus']];
for(const [id,status] of voiceControls){
 $(id).onclick=()=>{if(languages().canMatch)send(s.personal&&s.personalReady?'voice:system':'voice:personal')};
 const link=document.createElement('button');
 link.id=status+'Download';link.className='voiceFetch';link.hidden=true;
 link.onclick=()=>{if(languages().canMatch)send('voice:personal')};
 $(status).after(link);
}
function renderVoice(feedback,busy){
 app.classList.toggle('hasVoice',!!s.universal);
 const {canMatch,target,baseVoice}=languages();
 $('voiceLabel').textContent=$('trialVoiceLabel').textContent=canMatch?'本人音色':target+' · 不支持本人音色';
 const setNote=(el,text,tone)=>{
  if(el.textContent!==text)el.textContent=text;
  el.dataset.tone=tone||'';
 };
 for(const [id,status] of voiceControls){
  const button=$(id);
  button.parentElement.hidden=!s.universal;
  if(!s.universal)continue;
  button.hidden=!canMatch;
  const download=canMatch&&s.personalDownload&&!s.personalReady&&!busy;
  button.disabled=!canMatch||!!busy||(!s.personalReady&&!s.personal&&!download);
  button.setAttribute('aria-checked',canMatch&&!!s.personal&&!!s.personalReady);
  button.title=busy?'本句结束后可更改音色':!s.personalReady?feedback.text:s.personal?'关闭后，下一句使用'+baseVoice:s.profileMs?'使用已保存的样音合成'+target:'录制样音并开启本人音色';
  const link=$(status+'Download');
  link.hidden=!download;
  link.textContent='下载'+target+'本人音色';
  $(status).hidden=!!download;
  button.setAttribute('aria-describedby',download?link.id:status);
  $(status).title=feedback.text;
  setNote($(status),feedback.text,feedback.tone);
 }
 $('liveVoice').hidden=!s.universal||s.mode!=='global'||!feedback.short||!!s.error;
 if(!$('liveVoice').hidden)setNote($('liveVoice'),feedback.text,feedback.tone);
}
function renderOutput(){
 const enabled=!!s.universal, manual=s.pttKey&&s.pttKey!=='off', busy=s.phase!=='idle';
 const {to,canMatch,target,baseVoice,callouts}=languages();
 $('fixedVoice').hidden=enabled;
 $('openProfile').hidden=!enabled||(!canMatch&&!s.profileMs&&!s.profileInvalid);
 $('openOutput').hidden=!enabled;
 if(!enabled)return;
 $('openProfile').disabled=!!busy;
 $('profileSummary').textContent=!canMatch?'管理已保存的样音':s.profileMs?'试听与重录':s.profileInvalid?'重新录制':!s.personalReady&&s.personalDownload?'下载音色':'录制样音';
 $('outputSummary').textContent=(canMatch&&s.personal&&s.personalReady?'本人音色':baseVoice)+' · '+(manual?s.pttKey:'自动');
 if(panel!=='output')return;
 $('outputHeading').textContent=target+'音色';
 $('voiceChoices').hidden=!canMatch;
 $('baseVoiceName').textContent=baseVoice;
 $('baseVoiceInfo').textContent=to==='es'?'西班牙口音':'响应更快';
 $('localVoice').hidden=canMatch;
 $('localVoice').querySelector('span').textContent=baseVoice;
 $('localVoice').querySelector('small').textContent='不支持本人音色';
 for(const button of document.querySelectorAll('[data-voice]')){
  const personal=button.dataset.voice==='personal', selected=personal===(!!s.personal&&!!s.personalReady);
  button.classList.toggle('picked',selected);
  button.setAttribute('aria-pressed',selected);
  button.disabled=!canMatch||!!busy||(personal&&!s.personalReady&&!s.personalDownload);
 }
 $('voiceReady').textContent=s.personalReady?(s.profileMs?'已录制':'录制样音'):s.personalDownload?'下载音色':'请修复安装';
 const standard='使用'+target+baseVoice+'，适合快速报点。';
 $('voiceHelp').textContent=!canMatch?'译成'+target+'时会直接使用'+baseVoice+'。换回支持本人音色的语言后，将沿用之前的开关设置。':
  !s.personalReady&&s.personalDownload?'选择「本人音色」下载'+target+'音色模型。已有样音可以继续使用。':
  s.personal?'支持本人音色的语言共用一份样音。合成失败时改用'+baseVoice+'。可在「我的音色」中试听、重录或删除。':
  standard+(!s.personalReady?'当前未找到完整的音色模型。':s.profileMs?'开启「本人音色」即可使用已保存的样音，无需重录。':'录制一次样音，就能在支持的语言间共用。');
 $('gameKey').value=s.pttKey||'off';
 $('gameKey').disabled=!!busy;
 $('terms').disabled=!callouts||!!busy;
 $('terms').querySelector('small').textContent=!callouts?'仅中文转英语':s.termsReady?'常用报点':'下载报点模型';
 $('terms').setAttribute('aria-checked',callouts&&!!s.gameTerms);
 $('pttHelp').textContent=manual?'译音就绪后，8 秒内按住游戏里的 '+s.pttKey+' 键，直到发送完成。切窗或提前松开会取消。zhiyin 不代按游戏按键。':'松开翻译键后自动发送，适合自由麦。游戏需要按键说话时，请在上面选相同的发言键。';
 $('outputError').hidden=!s.outputError&&!busy;
 $('outputError').textContent=s.outputError||(busy?'发言结束后可更改设置':'');
}
$('openOutput').onclick=()=>show('output');
$('openProfile').onclick=()=>send(!s.personalReady&&s.personalDownload&&!s.profileMs&&languages().canMatch?'voice:personal':'profile:open');
for(const button of document.querySelectorAll('[data-voice]'))button.onclick=()=>send('voice:'+button.dataset.voice);
$('gameKey').onchange=e=>send('ptt:'+e.target.value);
$('terms').onclick=()=>send('terms:'+(s.gameTerms?'off':'on'));
$('outputDone').onclick=dismiss;

let profileReturn='', profileRetake=false;
const profileBars=Array.from({length:48},()=>{
 const bar=document.createElement('i');$('profileWave').append(bar);return bar
});
function profileMeter({level,ms}){
 $('profileTime').textContent=(Math.min(10000,ms)/1000).toFixed(1)+' / 10 秒';
 const bar=profileBars.shift();
 bar.style.transform='scaleY('+Math.max(.12,Math.min(1,level/67))+')';
 $('profileWave').append(bar);profileBars.push(bar);
}
function renderEnrollment(){
 const {to,canMatch,previewName}=languages();
 const phase=s.phase, recording=phase==='listening', opening=phase==='opening', finishing=phase==='finishing';
 const reviewing=!!s.draftMs, saved=!!s.profileMs, deleting=!!s.deleting;
 const busy=phase!=='idle', audition=['original','english','audition'].includes(phase);
 const ready=!deleting&&(reviewing||(saved&&!profileRetake));
 const duration=((s.draftMs||s.profileMs||0)/1000).toFixed(1)+' 秒';
 const step=deleting?'delete':ready?(reviewing?'review':'saved'):recording?'recording':'start';
 $('enroll').dataset.step=step;
 $('profileIcon').setAttribute('href',deleting?'#x':ready?'#phones':recording?'#mic':'#voiceIcon');
 $('profileStep').textContent=deleting?'删除已保存的样音？':({
    opening:'正在打开麦克风',listening:'正在录制，请开始朗读',finishing:'正在检查录音',
    original:'正在播放原声',audition:'正在合成本人音色',english:'正在播放'+previewName+'效果'
 })[phase]||(reviewing?'听听你的音色':ready?'已保存本人音色':'录制你的声音');
 $('profileDetail').textContent=deleting?'所有语言都将停用本人音色':ready?
    duration+(reviewing?' · 尚未保存':' · 已在本机加密保存'):
    opening?'看到「正在录制」后再说话':recording?'读完可以提前结束，10 秒后自动停止':finishing?'正在检查时长和音量':'找个安静的地方，自然说话约 8 到 10 秒';
 $('recordCard').hidden=deleting||ready;
 $('profileReview').hidden=!ready;
 $('profileExample').textContent=s.exampleText||'';
 $('profileExample').lang=canMatch?to:'en';
 const device=$('profileDevice').querySelector('span');
 device.textContent=device.title=s.mic||'当前麦克风';
 if(!recording&&!finishing){
    $('profileTime').textContent='0.0 / 10 秒';
    for(const bar of profileBars)bar.style.transform='';
 }
 for(const [id,kind] of [['listenRaw','original'],['listenEnglish','english']]){
    const playing=kind==='original'?phase==='original':phase==='audition'||phase==='english';
    $(id).disabled=(!playing&&busy)||(kind==='english'&&!s.personalReady);
    $(id).querySelector('use').setAttribute('href',playing?'#x':'#play');
    $(id).querySelector('span').textContent=playing?'停止':kind==='original'?'听原声':'听'+previewName+'效果';
 }
 const privacy=deleting?'本机保存的样音将被移除。以后再次开启本人音色时，需要重新录制。':
    ready?(reviewing?'支持本人音色的语言共用这段样音。'+(saved?'新样音会替换旧样音。':'样音由当前 Windows 账户加密。'):'日常翻译只读取这段样音，不保存新的发言。')+'试听只在本机播放。':
    (s.pausedLive?'翻译已暂停，退出后自动恢复。':'')+'请先结束通话，只录自己的声音。点「保存并开启」后，样音才会加密保存在本机。';
 const manageOnly=!canMatch&&!deleting;
 $('profilePrivacy').textContent=manageOnly?'当前目标语言不支持本人音色。你可以在此管理样音，或切换到支持的语言后试听和重录。':privacy;
 $('profileExample').hidden=$('listenEnglish').hidden=!canMatch;
 if(manageOnly){
  $('recordCard').hidden=true;
  $('profileStep').textContent=s.profileInvalid?'样音无法读取':'已保存本人音色';
  $('profileDetail').textContent=s.profileInvalid?'可删除后在支持的语言下重新录制':duration+' · 已在本机加密保存';
 }
 const message=s.error||(canMatch&&!s.personalReady?(s.personalDownload?'请先返回主界面，点击「本人音色」下载语音模型。':'音色组件不完整，请修复安装后重试。'):s.profileInvalid&&!reviewing&&!deleting?'原样音无法读取，请重新录制或删除。':'');
 $('profileAlert').hidden=!message||(manageOnly&&!s.error);$('profileAlert').textContent=message;
 const main=$('profileMain');
 main.hidden=manageOnly&&!saved;
 main.disabled=finishing||audition||(!deleting&&!s.personalReady&&(!ready||reviewing));
 main.querySelector('span').textContent=deleting?'确认删除':reviewing?'保存并开启':ready?'完成':opening?'取消录制':recording?'结束录制':finishing?'正在检查录音':'开始录制';
 main.querySelector('use').setAttribute('href',deleting||opening?'#x':ready?'#check':'#mic');
 $('profileRetry').hidden=!canMatch||!ready||busy||!s.personalReady;
 $('profileDelete').hidden=deleting||reviewing||busy||!(saved||s.profileInvalid)||profileRetake;
 $('profileCancel').hidden=ready&&!reviewing&&!deleting||opening||finishing||audition;
 $('profileCancel').textContent=deleting?'保留样音':reviewing?'放弃新样音':recording?'取消录制':profileRetake?'返回':'稍后再说';
}
$('profileMain').onclick=()=>{
 if(s.deleting)send('profile:delete-confirm');
 else if(s.phase==='opening'||s.phase==='listening')send('profile:stop');
 else if(s.draftMs)send('profile:save');
 else if(s.profileMs&&!profileRetake)dismiss();
 else send('profile:record');
};
$('profileRetry').onclick=()=>{profileRetake=true;send('profile:retry')};
$('profileDelete').onclick=()=>send('profile:delete');
$('profileCancel').onclick=()=>{
 if(s.deleting)send('profile:keep');
 else if(s.phase!=='idle')send('cancel');
 else if(profileRetake&&s.profileMs){profileRetake=false;send('profile:retry')}
 else dismiss();
};
$('listenRaw').onclick=()=>send(s.phase==='idle'?'profile:play':'profile:stop');
$('listenEnglish').onclick=()=>send(s.phase==='idle'?'profile:english':'profile:stop');
function render(){
 renderLanguages();
 renderPack();
 renderOutput();
 if(panel==='enroll')renderEnrollment();
 $('back').disabled=false;
 const {from,to,source,target,example,canDemo}=languages();
 const direction=source+' → '+target;
 const gameKey=s.pttKey&&s.pttKey!=='off'?s.pttKey:'';
 const live=s.mode==='global',busy=s.phase!=='idle';
 const systemMissing=needsSystem(catalogIndex.get(to));
 const offerPack=s.universal&&!busy&&(systemMissing||s.missing?.includes(to));
 const sharedMissing=s.recognitionReady===false;
 const bypass=live?s.bypass||[]:[],clients=live?s.connected||[]:[];
 const feedback=voiceFeedback(s);
 renderVoice(feedback,busy);
 renderCable(live,clients,bypass,gameKey);
 const first=arr=>arr.length>1?arr[0]+' 等 '+arr.length+' 个应用':arr[0]||'';
 const direct=first(bypass), connected=first(clients);
 const risk=live&&(direct?direct+' 正在用其他麦克风，仍会录到原声':s.inputMuted?'麦克风已静音或输入音量为零':s.checkError||'');
 const waiting=live&&!clients.length&&!s.checkError;
 $('keyGuide').textContent='在目标应用中选择 CABLE Output。按住翻译键说'+source+'，松开后'+(gameKey?'按住发言键 '+gameKey+'，直到'+target+'发完。':'发送'+target+'。发语音消息时，等译音发完再结束录音。');
 $('privacyGuide').textContent='开启后，知音从麦克风读取声音，平时传原声，按住时在本机翻译。日常发言不保存，系统默认设备保持不变。';
 $('trialGuide').textContent=s.outputError||'仅在本机播放，不会送入虚拟麦克风。';
 $('version').textContent='zhiyin · '+(s.version||'Windows x64')+' · 虚拟麦克风版';
 app.dataset.mode=s.mode;app.dataset.phase=s.phase;app.dataset.warning=!!risk;
 const stageShort={opening:'连接中',listening:'采集中',finishing:'收尾中',thinking:'翻译中',waiting:'等待发言',speaking:'发送中'};
 $('stageStatus').textContent=live?(risk?'需检查':stageShort[s.phase]||(waiting?'等待接入':'直通中')):cablePending?'连接中':offerPack?'待下载':'待机';
 $('stageMeta').textContent=!s.engine?'引擎不完整':systemMissing?'缺系统语音':offerPack?'模型按需下载':live?(connected?connected:gameKey?'发言键 '+gameKey:'CABLE Output'):s.cable?'VB-CABLE 就绪':'本机试听可用';
 $('headline').textContent=live?(phaseNames[s.phase]||(waiting?'等待应用接入':'原声直通')):cablePending?'正在开启翻译':'语音翻译已关闭';
 if(live&&s.phase==='thinking'&&feedback.short)$('headline').textContent=s.voice?.stage==='ready'?'译音已就绪':'正在合成语音';
 if(live&&!busy&&s.inputMuted)$('headline').textContent='麦克风已静音';
 $('toggle').querySelector('span').textContent=live?'关闭翻译':cablePending?'正在开启…':offerPack?(systemMissing?'添加系统语音':'下载翻译组件'):'开启翻译';
 $('toggle').querySelector('use').setAttribute('href',!live&&offerPack?(systemMissing?'#gear':'#download'):'#power');
 if(live&&s.phase==='waiting')$('headline').textContent='请按住 '+gameKey+' 发言';
 $('toggle').setAttribute('aria-pressed',live);
 $('toggle').disabled=$('miniPower').disabled=cablePending;
 $('miniStatus').textContent=live?(risk?'请检查应用输入':s.error?'请检查麦克风':phaseNames[s.phase]||(waiting?'等待应用接入':'原声直通 · 按住翻译')):'翻译已关闭';
 if(live&&!risk&&!s.error&&!waiting&&feedback.short){
    $('miniStatus').textContent=busy?(s.phase==='speaking'?'发送中 · ':'')+feedback.short:'原声直通 · '+feedback.short;
    $('miniStatus').title=feedback.text;
 }else $('miniStatus').title='';
 if(live&&gameKey&&!risk&&!s.error&&s.phase==='waiting')$('miniStatus').textContent='请按住 '+gameKey+' 发送';
 if(live&&gameKey&&!risk&&!s.error&&s.phase==='speaking')$('miniStatus').textContent='发送中 · 按住 '+gameKey;
 $('try').disabled=cablePending;
 $('testLabel').textContent=live?'麦克风状态':'本机试听';
 $('try').querySelector('use').setAttribute('href',live?'#talk':'#phones');
 $('clientHint').textContent=live?(risk?direct?direct+' 仍用原声':'请检查':connected?connected+' 正在使用':'查看接入方法'):'麦克风或示例';
 $('clientHint').className='spacer '+(risk?'warn':connected?'online':'');
 $('clientHint').title=direct||clients.join('、');
 $('shortcut').querySelector('.key').textContent=keyName(s.key);$('shortcut').disabled=busy;
 for(const el of document.querySelectorAll('[data-key]')){
   el.classList.toggle('picked',Number(el.dataset.key)===s.key);el.disabled=busy;
 }
 const warned=s.error||s.portError||risk||(!s.engine?'语音引擎不完整，请重新安装':'');
 const during={listening:'已暂停原声，松开后翻译',thinking:'正在本机翻译，请保持录音',speaking:'正在发送'+target+'，发完后再结束录音'};
 const pttHint=live&&gameKey?({idle:'按住翻译键说话，松开后按住 '+gameKey+' 发送',thinking:'正在翻译，请按住游戏发言键 '+gameKey,waiting:'请在 8 秒内按住 '+gameKey+'，直到发送完成',speaking:'请继续按住 '+gameKey+'，直到发送完成'})[s.phase]:'';
 const foot=warned||pttHint||s.outputError||(live?during[s.phase]||(waiting?'请在目标应用中选择 CABLE Output':'按住说'+source+'，松开后发送'+target):cableStopped?'已关闭，请在应用中切回原麦克风':'本地翻译 · 不更改系统默认设备');
 $('foot').textContent=foot;$('foot').title=foot;
 const footer=$('foot').parentElement;
 footer.classList.toggle('warn',!!warned||!!s.outputError);
 $('packCurrent').textContent=systemMissing?'添加'+target+' Windows 语音':sharedMissing?'先选好语言，再下载所需模型':'下载'+target+'翻译组件';
 $('packCurrent').hidden=!offerPack;
 $('foot').hidden=!!offerPack;
 footer.querySelector('svg').style.display=(live||warned||offerPack)?'none':'block';
 $('model').textContent=systemMissing?'缺少'+target+' Windows 语音':offerPack?(sharedMissing?'翻译组件待下载':target+'语言包待下载'):s.engine?direction+' · 就绪':'未找到引擎';
 $('device').textContent=s.mic||'自动识别'; $('device').title=s.mic||'';
 $('player').textContent=s.player||'系统默认'; $('player').title=s.player||'';
 $('connectLabel').textContent=live?(risk?'请检查':connected?'正在使用':'等待应用接入'):s.cable?'已就绪':'查看设置';
 $('liveSource').textContent=$('liveSource').title=s.mic||'暂未检测到';
 $('routeValue').textContent=s.cable||live?cableName().split(/\s*[(（]/)[0]:'查看设置';
 $('routeValue').title=cableName();
 $('listeners').textContent=$('listeners').title=!live?'未监测':s.checkError?'暂时无法确认':clients.join('、')||'尚无应用';
 $('listeners').classList.toggle('active',!!clients.length);
 $('liveWarning').hidden=!risk;
 $('liveWarning').textContent=bypass.length?bypass.join('、')+' 正在直接使用其他麦克风。请将该应用的输入切换为 CABLE Output。':risk||'';
 $('liveState').textContent=s.error?'翻译提示':busy?phaseNames[s.phase]:s.text?'最近译文':'发言提示';
 $('liveText').textContent=s.error||(!live?'语音翻译已关闭。':s.phase==='listening'?'请说'+source+'，松开后翻译。':s.phase==='thinking'?'正在本机翻译…':s.text||(waiting?'开启应用录音后，这里会显示正在使用虚拟麦克风的应用。':'按住'+keyName(s.key)+'说一句'+source+'试试。'));
 $('liveGuide').textContent='知音不会更改系统默认设备。平时保持开启即可传原声，关闭后请在应用中切回原麦克风。';
 if(s.phase==='thinking'&&feedback.short&&!s.error){
    $('liveState').textContent=$('headline').textContent;
    $('liveText').textContent=target+'已译好，正在准备声音…';
 }
 $('liveText').lang=s.text&&$('liveText').textContent===s.text?to:'zh-CN';
 if(pttHint&&!risk)$('liveGuide').textContent=pttHint+'。切换窗口会取消本句。系统默认设备保持不变。';
 $('liveOff').textContent=live?'关闭翻译':'返回';
 if(panel==='test'){
    $('boxMode').textContent=s.error?'未完成':s.phase==='listening'?'松开后翻译':demo&&example?example:busy?(s.phase==='speaking'?'正在本机播放':phaseNames[s.phase]):s.text?target+'译文':'按住下方按钮说'+source;
    $('transcript').textContent=s.error||s.text||(s.phase==='thinking'?'正在本机翻译…':s.phase==='listening'?'我在听…':'松开后，这里会显示'+target+'译文。');
    {
       if(!busy&&(s.mode!=='test'||(!s.error&&!s.text))){
          $('boxMode').textContent=direction+' · 最长 15 秒';
          $('transcript').textContent='按住下方按钮或'+keyName(s.key)+'，看到“正在聆听”后说'+source+'。';
       }else if(s.phase==='opening'){
          $('boxMode').textContent='正在打开麦克风';
          $('transcript').textContent='请继续按住，等麦克风就绪。';
       }else if(s.phase==='listening'){
          $('boxMode').textContent='正在聆听';
          $('transcript').textContent='请说'+source+'，松开后试听'+target+'。';
       }else if(s.phase==='finishing'){
          $('boxMode').textContent='录音结束';
          $('transcript').textContent='正在准备翻译…';
       }
    }
    if(s.universal&&s.voice?.demo&&example&&!s.error)$('boxMode').textContent='内置例句 · '+example;
    if(s.universal&&s.phase==='thinking'&&feedback.short){
       if(!s.voice?.demo)$('boxMode').textContent='本机试听 · '+direction;
       $('transcript').textContent=target+'已译好，正在准备声音…';
    }
    $('transcript').lang=s.text&&$('transcript').textContent===s.text?to:'zh-CN';
    $('hold').disabled=(s.mode!=='test')||s.phase==='finishing'||s.phase==='thinking'||s.phase==='speaking';
    $('hold').querySelector('span').textContent=s.phase==='opening'?'请继续按住':s.phase==='listening'?'松开翻译':'按住说话';
    const needDemo=s.universal&&s.missingDemo?.includes(from);
    $('sample').hidden=s.universal&&!canDemo&&!busy;
    $('sample').disabled=s.mode!=='test';
    $('sample').querySelector('span').textContent=busy?(s.phase==='speaking'?'停止播放':'取消'):needDemo?'下载'+source+'例句语音':'试听内置例句';
    $('sample').querySelector('use').setAttribute('href',busy?'#x':needDemo?'#download':'#play');
 }
 if(s.phase!=='listening'){
    $('meter').style.transform='scaleX(0)';bars.forEach(b=>b.style.transform='');
 }
}
window.receive=v=>{
 if(v.languages)applyCatalog(v.languages);
 if('show'in v){show(v.show);return}
 if(!v.mode&& !('level'in v))return;
 if('level'in v){
    if(panel==='enroll'){if(s.phase==='listening')profileMeter(v);return}
    $('meter').style.transform='scaleX('+Math.max(.015,v.level/100)+')';
    bars.forEach((b,i)=>b.style.transform='scaleY('+(.5+v.level*.013*(1+Math.sin(i*3+v.ms/130)*.35))+')');
    $('boxMode').textContent='正在聆听  '+(v.ms/1000).toFixed(1)+' s';return
 }
 if(v.enrolling&&!s.enrolling){
    profileReturn=panel;profileRetake=false;held=false;demo=false;s=v;show('enroll');return
 }
 if(!v.enrolling&&s.enrolling){
    s=v;
    if(v.mode==='test')show('test');
    else if(profileReturn==='prefs'||profileReturn==='output')show(profileReturn);
    else {dismiss();render()}
    profileReturn='';return
 }
 if(v.phase==='opening'||v.phase==='listening')demo=false;
 if(v.mode==='global'&&panel==='test'){held=false;panel='live';dismiss()}
 if(!panel)$('controls').inert=false;
 $('settings').disabled=false;
 if(cableChecking)cableChecked=true;
 cablePending=false;cableChecking=false;
 s=v;render();
};
$('titlebar').onpointerdown=e=>{if(e.button===0&&!e.target.closest('button'))send('drag')};
for(const id of ['close','minimize','compact'])$(id).onclick=()=>send(id);
$('toggle').onclick=$('miniPower').onclick=()=>{
 if(s.mode==='global')stopCable();else startCable();
};
$('settings').onclick=()=>{send('sync');show('prefs')};
$('shortcut').onclick=()=>show('keys');
$('try').onclick=()=>show(s.mode==='global'?'live':'test');
$('back').onclick=$('veil').onclick=dismiss;
$('connection').onclick=()=>show(s.mode==='global'?'live':'setup');
$('routeHelp').onclick=()=>show('setup');
$('local').onclick=()=>show('test');
$('liveOff').onclick=()=>{if(s.mode==='global')stopCable();dismiss()};
$('cableAction').onclick=()=>{
 if(s.mode==='global')dismiss();
 else if(!s.cable)send('cable:website');
 else startCable();
};
$('cableRefresh').onclick=()=>{
 cableChecking=true;render();send('sync');
};
for(const el of document.querySelectorAll('[data-key]'))el.onclick=()=>{send('key:'+el.dataset.key);dismiss()};
$('sample').onclick=()=>{if(s.phase!=='idle'){demo=false;held=false;send('cancel')}else if(!s.universal||languages().canDemo){demo=!s.missingDemo?.includes(languages().from);send('demo')}};
function startHold(){if(!held&&panel==='test'&&s.phase==='idle'&&s.mode==='test'){demo=false;held=true;send('press')}}
function release(){if(held){held=false;send('release')}}
$('hold').onpointerdown=e=>{if(e.button===0&&e.isPrimary){e.currentTarget.setPointerCapture(e.pointerId);startHold()}};
$('hold').onpointerup=release;
$('hold').onlostpointercapture=$('hold').onpointercancel=$('hold').onblur=()=>{if(held){held=false;send('cancel')}};
$('hold').onkeydown=e=>{if(e.code==='Space'||e.code==='Enter'){e.preventDefault();if(!e.repeat)startHold()}};
$('hold').onkeyup=e=>{if(e.code==='Space'||e.code==='Enter')release()};
document.onkeydown=e=>{if(e.key==='Escape'&&!packDialog.open&&!picker.open){if(panel)dismiss();else if(s.phase!=='idle')send('cancel');else if(compact)send('compact')}};
window.onblur=()=>{
 if(panel==='test'||panel==='enroll'){held=false;demo=false;send('preview-blur')}
 else if(held){held=false;send('cancel')}
};
document.oncontextmenu=e=>e.preventDefault();
send('sync');
