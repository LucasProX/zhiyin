'use strict';
const $=id=>document.getElementById(id);
const app=$('app'), bars=[...document.querySelectorAll('#wave i')];
const send=s=>window.ipc.postMessage(s);
let s={mode:'off',phase:'idle',key:5,engine:true,cable:false}, panel='', compact=false, setupMessage='', demo=false, prevFocus, held=false;
const keyName=k=>k===119?'F8':'鼠标侧键 '+(k===6?'5':'4');
const prefersReduced=matchMedia('(prefers-reduced-motion:reduce)');
const phaseNames={opening:'正在打开麦克风',listening:'正在聆听',finishing:'正在收尾',thinking:'正在翻译',waiting:'等待游戏发言键',speaking:'正在发送'};
const languageNames={zh:'中文',en:'英语',es:'西班牙语'};
const exampleLines={zh:'左边有两个人，我们一起过去。',en:"There are two people on the left. Let's go together.",es:'Hay dos personas a la izquierda. Necesito ayuda.'};
function languages(state=s){
 const from=state.universal&&Object.hasOwn(languageNames,state.from)?state.from:'zh';
 const to=state.universal&&Object.hasOwn(languageNames,state.to)&&state.to!==from?state.to:from==='zh'?'en':'zh';
 return {from,to,source:languageNames[from],target:languageNames[to],
  canMatch:to==='en'||to==='es',baseVoice:to==='es'?'默认音色':'系统音色',
  previewName:to==='es'?'西语':'英文',callouts:from==='zh'&&to==='en'};
}
function setLanguages(from,to){
 if(!s.universal||s.phase!=='idle'||s.deviceBusy||s.installing||s.pack||panel||from===to)return;
 send('languages:'+from+':'+to);
}
for(const id of ['languageFrom','languageTo']){
 const select=$(id);
 for(const [code,name] of Object.entries(languageNames))select.add(new Option(name,code));
 select.onchange=()=>{
  const {from,to}=languages(),picked=select.value;
  // Choosing the language on the opposite side swaps the pair in one update.
  if(id==='languageFrom')setLanguages(picked,picked===to?from:to);
  else setLanguages(picked===from?to:from,picked);
 };
}
$('swapLanguages').onclick=()=>{const {from,to}=languages();setLanguages(to,from)};
$('packCurrent').onclick=()=>{const {from,to}=languages();setLanguages(from,to)};
function renderLanguages(){
 const {from,to,source,target,canMatch}=languages();
 const locked=s.phase!=='idle'||!!s.deviceBusy||!!s.installing||!!s.pack;
 $('languages').hidden=$('miniPair').hidden=!s.universal;
 $('fixedPair').hidden=!!s.universal;
 app.classList.toggle('packVoice',!canMatch);
 if(!s.universal)return;
 $('miniPair').textContent=source+' → '+target;
 for(const opt of $('languageTo').options){
  const label=languageNames[opt.value]+(s.missing?.includes(opt.value)&&opt.value!==to?' · 下载':'');
  if(opt.text!==label)opt.text=label;
 }
 if($('languageFrom').value!==from)$('languageFrom').value=from;
 if($('languageTo').value!==to)$('languageTo').value=to;
 $('languageFrom').disabled=$('languageTo').disabled=$('swapLanguages').disabled=locked;
 $('swapLanguages').title=locked?'本句结束后可切换方向':'交换方向 · '+target+' → '+source;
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
 const loading=phase==='loading', ready=phase==='ready', failed=phase==='failed';
 const blocked=s.phase!=='idle'||s.deviceBusy||s.installing;
 const pct=Math.min(100,Math.max(0,Math.round(Number(pack.pct)||0)));
 packDialog.dataset.state=phase;
 $('packTitle').textContent=title;
 $('packHint').textContent=ready?(blocked?'已安装，发言或设备操作结束后即可切换。':'已安装，现在可以离线使用。'):
    failed?'安装未完成，当前设置已保留。':
    loading?(pct===100?'正在校验和安装…':'正在下载，安装后可离线使用。'):
    '仅下载缺少的组件，安装后自动切换。';
 $('packParts').textContent=parts;
 $('packSize').textContent=ready?'已安装':'约 '+mb+' MB';
 $('packProgress').hidden=!loading;
 $('packBar').value=pct;
 $('packPercent').textContent=pct+'%';
 $('packMessage').hidden=!message;
 if($('packMessage').textContent!==(message||''))$('packMessage').textContent=message||'';
 $('packCancel').textContent=loading?'取消下载':ready?'稍后切换':failed?'取消':'稍后再说';
 $('packInstall').hidden=loading;
 $('packInstall').disabled=loading||!!blocked;
 $('packInstall').textContent=ready?'立即切换':failed?'重试':'下载并安装';
 if(!packDialog.open)packDialog.showModal();
 if(loading&&document.activeElement!==$('packCancel'))$('packCancel').focus({preventScroll:true});
}
$('packInstall').onclick=()=>{
 if(!s.pack||$('packInstall').disabled)return;
 $('packInstall').disabled=true;
 send(s.pack.phase==='ready'?'pack:apply':'pack:install');
};
$('packCancel').onclick=()=>send('pack:cancel');
packDialog.oncancel=e=>{e.preventDefault();send('pack:cancel')};
bars.forEach((b,i)=>b.style.setProperty('--d',(-.15*(i%5))+'s'));
function resize(){app.style.transform='scale('+Math.min(innerWidth/(compact?346:428),innerHeight/(compact?100:640))+')'}
window.addEventListener('resize',resize);
window.mini=value=>{compact=value;app.classList.toggle('compact',value);resize();if(s.pack)renderPack()};
resize();

function draw(){
 const ctx=$('ribbons').getContext('2d');
 ctx.scale(2,2);
 // The two woven bundles share the orb's center but move in opposite directions.
 const threads=[
   [[0,'#60c7ff'],[.26,'#5399ff'],[.50,'#6962ff'],[.81,'#b687ff'],[1,'#cd99f5']],
   [[0,'#98beff'],[.30,'#8696ff'],[.57,'#ad89ff'],[.80,'#f196ed'],[1,'#ffbef6']],
   [[0,'#65deff'],[.25,'#2bc8f6'],[.5,'#7bafff'],[.76,'#9a93ff'],[1,'#6ccaff']]
 ];
 const inks=threads.map(cols=>{const g=ctx.createLinearGradient(0,0,428,0);for(const [p,c] of cols)g.addColorStop(p,c);return g});
 const dots=[[46,48,2],[81,136,1.3],[18,128,1.9],[329,57,1.7],[384,131,2.6],[299,189,1.9],[123,34,1.6],[59,167,1.8],[389,69,1.3],[105,181,1.5],[363,163,1.4],[38,101,1.2]];
 let prev=0;
 function paint(now){
  if(now && (now-prev<32||document.hidden||compact||panel||s.pack)){requestAnimationFrame(paint);return}
  prev=now;
  const t=now*.00057;
  ctx.clearRect(0,0,428,227);
  for(let layer=0;layer<3;layer++){
   const phase=t*(layer===1?-1:1)+layer*1.8;
   for(let j=0;j<28;j++){
    let a=j/27;
    const l=101+Math.sin(phase)*13, r=111+Math.cos(phase*.85)*13;
    ctx.beginPath();
    ctx.moveTo(-14,l+Math.sin(layer*2+phase*.15)*16+(a-.5)*18);
    ctx.bezierCurveTo(39,51+a*104+layer*3+6*Math.sin(phase),85,180-107*a+layer*6+8*Math.cos(phase),141,111+12*Math.cos(a+phase));
    ctx.bezierCurveTo(181,82,233,143,286,117+10*Math.sin(phase+a));
    ctx.bezierCurveTo(349,42+93*a+16*Math.sin(phase),381,184-112*a+14*Math.cos(phase),444,r+(a-.5)*26);
    ctx.lineWidth=j===0?.93:.63;
    ctx.globalAlpha=(.16+.3*Math.pow(Math.abs(2*a-1),2))*(layer===1?.8:.97);
    ctx.strokeStyle=inks[layer];ctx.stroke();
   }
  }
  dots.forEach(([x,y,r],i)=>{
   let f=Math.sin(t+i*29);y+=f*3;
   ctx.fillStyle=x>210?'#a989ff':'#5aabff';ctx.globalAlpha=.42+.22*f;
   ctx.beginPath();ctx.arc(x,y,r,0,Math.PI*2);ctx.fill();
  });
  ctx.globalAlpha=1;
  if(!prefersReduced.matches)requestAnimationFrame(paint);
 }
 paint(0);
}
draw();
function show(name) {
 if(s.pilot&&(name==='setup'||name==='repair'))name='live';
 if(!panel)prevFocus=document.activeElement;
 if(panel==='test'&&name!=='test'&&name!=='enroll')send('stop');
 if(compact)send('compact');
 panel=name; $('sheet').scrollTop=0; $('sheet').hidden=$('veil').hidden=false;
 $('sheetTitle').textContent={keys:'发言按键',prefs:'偏好设置',setup:'设置虚拟麦克风',repair:'恢复日常音频',test:'本机试听',live:'麦克风状态',inputs:'接入范围',devices:'设备检测与适配',output:'语音与发言',enroll:'我的音色'}[name];
 for(const el of document.querySelectorAll('.pane'))el.hidden=el.id!==name;
 for(const id of ['titlebar','caption','controls','mini','packCurrent'])$(id).inert=true;
 if(document.activeElement===document.body)$('back').focus({preventScroll:true}); 
 if(name==='test'){demo=false;if(s.mode!=='test')send('trial')}
 if(name==='inputs')inspectInputs();
 if(name==='devices')openDevices();
 render();
}
function dismiss(){
 if(!panel)return;
 if(panel==='enroll'&&s.enrolling){send('profile:close');return}
 if(panel==='devices'&&(s.deviceBusy||devicePending))return;
 if(panel==='test'){held=false;send('stop')}
 panel=''; $('sheet').hidden=$('veil').hidden=true;
 for(const id of ['titlebar','caption','controls','mini','packCurrent'])$(id).inert=false;
 if(prevFocus)prevFocus.focus({preventScroll:true});
}
let repairKnown=false, choicesStamp='';
function renderRepair(){
 if(panel!=='repair')return;
 const current=s.audio?.defaults?.filter(d=>d.cable)||[],list=s.audio?.devices||[];
 const stamp=JSON.stringify(s.audio);
 if(stamp!==choicesStamp){
    choicesStamp=stamp; $('choices').replaceChildren();
    repairKnown=!!current.length&&current.every(d=>d.known&&list.some(e=>e.physical&&e.flow===d.flow&&e.id===d.known));
    const rows=repairKnown?[...new Set(current.map(d=>d.known))]:['input','output'].filter(f=>current.some(d=>d.flow===f));
    for(const key of rows){
       const known=repairKnown&&list.find(d=>d.id===key);
       const row=document.createElement('label'), kind=known?known.flow:key;
       row.textContent=kind==='input'?'麦克风':'扬声器';
       if(known){
          const value=document.createElement('small');value.textContent=known.name;value.title=known.name;row.append(value);
       }else{
          const select=document.createElement('select');select.id='choose-'+kind;
          const valid=list.filter(d=>d.physical&&d.flow===kind);
          const preferred=current.find(d=>d.flow===kind&&d.known)?.known || s.audio.defaults.find(d=>d.flow===kind&&d.physical)?.id;
          if(valid.length!==1&&!preferred)select.add(new Option(valid.length?'选择日常使用的设备':'请先连接设备',''));
          for(const d of valid)select.add(new Option(d.name,d.id,false,d.id===preferred));
          select.onchange=renderRepair;row.append(select);
       }
       $('choices').append(row);
    }
 }
 $('repairHelp').textContent=repairKnown?'可恢复之前的麦克风和播放设备，避免把电脑声音送入麦克风。':'请选择平常用的设备，避免把电脑声音送入麦克风。';
 $('repairNote').textContent=s.error||'仅恢复指向 VB-CABLE 的 Windows 默认项，其他设备保持不变。';
 $('restore').disabled=!current.length||Array.from($('choices').querySelectorAll('select')).some(a=>!a.value);
 if(!current.length){$('repairHelp').textContent='设备已经恢复。返回主窗口即可开启翻译。';$('restore').disabled=false;}
}
function inspectInputs(quiet=false){
 if(quiet!==true){
  $('inputRows').replaceChildren();
  $('inputHelp').textContent='正在检查录音设备…';
 }
 send('inspect-inputs');
}
function listInputs(data){
 if(panel!=='inputs')return;
 const list=$('inputRows'), entries=data.inputs||[], previousScroll=list.scrollTop;
 list.replaceChildren();
 const rank=d=>d.primary?0:d.live?1:d.attached?2:3;
 for(const d of [...entries].sort((a,b)=>rank(a)-rank(b))){
    const row=document.createElement('div'), dot=document.createElement('i');
    const copy=document.createElement('div'), name=document.createElement('div'), reason=document.createElement('div');
    dot.className='stateDot';copy.className='inputCopy';name.className='name';reason.className='reason';
    const live=d.live&&s.mode==='global';
    const standby=d.passive&&d.attached&&!live&&s.mode==='global';
    if(live)row.className='linked';
    else if(standby)row.className='standby';
    name.textContent=d.name;
    reason.textContent=live?(d.primary?(d.handsFree?'蓝牙 · 当前翻译来源':'当前翻译来源'):'同步静音和发送译音'):
       standby?'蓝牙待命 · 录音应用使用时自动接入':d.passive?'已适配蓝牙 · 翻译已关闭':
       d.attached?(s.mode==='global'?'等待音效连接':'已适配 · 翻译已关闭'):d.status;
    if(live&&d.pairedSupport==='active')reason.textContent+=' · 防卡顿已开启';
    if(live&&d.pairedSupport==='unavailable')reason.textContent='防卡顿未启动 · 蓝牙录音可能断续';
    if(standby&&d.pairedSupport==='standby')reason.textContent='蓝牙待命 · 录音时自动防卡顿';
    if(d.inputMuted&&d.attached)reason.textContent='麦克风已静音或输入音量为零';
    copy.append(name,reason);row.append(dot,copy);list.append(row);
 }
 list.scrollTop=previousScroll;
 const standby=entries.some(d=>d.passive&&d.attached&&!d.live);
 $('inputHelp').textContent=data.error||(s.mode==='global'?(standby?'蓝牙待命时不占用麦克风。实心蓝点表示已接入，其他输入仍会传出原声。':'实心蓝点表示已接入。其他输入、RAW 和独占录音仍可能传出原声。'):'开启后自动连接已适配的麦克风。蓝牙只在录音应用使用时接入。');
 if(!data.error&&s.mode==='global'&&entries.some(d=>d.live&&d.pairedSupport==='active')){
    $('inputHelp').textContent='正在给这副耳机的通话播放端送静音，避免录音卡顿。结束录音或关闭翻译后自动停止。';
 }
}
let adapter=null, deviceResult=null, deviceConfirm='', devicePending=false, deviceRefreshTimer;
function refreshChangedDevices(){
 clearTimeout(deviceRefreshTimer);
 if(panel!=='inputs'&&panel!=='devices')return;
 deviceRefreshTimer=setTimeout(()=>{
  if(s.deviceBusy||devicePending)return;
  if(panel==='inputs')inspectInputs(true);
  if(panel==='devices'){
   deviceConfirm='';deviceResult=null;
   send('device-inspect');
  }
 },450);
}
function openDevices(){
 adapter=null; deviceResult=null; deviceConfirm=''; devicePending=false;
 send('device-inspect');
}
function drawDevices(){
 if(panel!=='devices')return;
 const busy=!!s.deviceBusy||devicePending, ready=!!adapter, n=adapter?.attached||0;
 const canAdd=!!adapter?.trusted && adapter.candidates>0, canUndo=!!adapter?.trusted && adapter.removable>0;
 const done=!!deviceResult && !deviceResult.error;
 const title=$('deviceTitle'), hint=$('deviceHint'), guide=$('deviceGuide'), btn=$('devicePrimary');
 $('deviceIcon').setAttribute('href',done?'#check':'#mic');
 const tag=$('deviceHero');
 tag.dataset.kind=busy?'busy':deviceResult?.error||deviceConfirm==='detach'?'notice':done?'success':'normal';
 $('hardwareRows').hidden=busy;
 $('back').disabled=busy;
 if(busy){
  title.textContent='正在检查麦克风'; hint.textContent=s.deviceMessage||'准备检测…';
  guide.textContent='检测期间请勿开始通话或录音。检测结束后会释放麦克风。';
 }else if(deviceResult?.error){
  title.textContent='没有完成检测'; hint.textContent='当前结果不能确认译音已送达';
  guide.textContent=deviceResult.error;
 }else if(done){
  const r=deviceResult, list=r.devices||[];
  title.textContent=r.restored?'适配已撤销':'本机录音验证通过';
  hint.textContent=r.restored?'已保留原有设备设置':(r.completed||list.length)+' 个输入 · 普通与通信模式均通过';
  guide.textContent=r.restored?'重新打开录音应用后生效。':(r.translationAndSynthesisMs?'样例翻译与合成用时 '+(r.translationAndSynthesisMs/1000).toFixed(2)+' 秒。':'')+'按住静音、英语回读和录音流恢复均通过。游戏发言仍取决于游戏设置。';
 }else if(deviceConfirm==='detach'){
  title.textContent='撤销本次版本的适配';hint.textContent=adapter.removable+' 个设备将恢复原有音效';
  guide.textContent='只移除由本版创建且未被改动的关联。翻译将关闭，原有专用安装会保留。';
 }else if(deviceConfirm==='attach'){
  title.textContent='允许接入并检测';hint.textContent=adapter.candidates+' 个新输入 · 需要 Windows 确认';
  guide.textContent='将给候选麦克风添加音效并发送合成样例。逐台验证，失败时尝试恢复该台，成功的适配会保留。请先结束所有通话和录音。';
 }else if(!ready){
  title.textContent='正在扫描录音设备'; hint.textContent='保留默认输入和原厂音效';guide.textContent='只读取设备信息，不会打开麦克风。';
 }else{
  title.textContent=canAdd?'可接入 '+adapter.candidates+' 个新设备':n?'已关联 '+n+' 个麦克风':adapter.candidates?'找到 '+adapter.candidates+' 个候选输入':'尚无可用麦克风';
  hint.textContent=adapter.candidates&&!canAdd?'另有 '+adapter.candidates+' 个输入尚未接入，仍传原声':'不会切换游戏或系统的麦克风';
  if(!n&&adapter.candidates&&!canAdd)hint.textContent='尚未接入，按键时仍传原声';
  guide.textContent=(adapter.note?adapter.note+'。':'')+(n?'回读会暂停翻译并发送合成音。已启用防卡顿的耳机会同时播放静音。请先结束通话和录音。':'只处理可核实的实体麦克风，其他输入保持原样。');
 }
 const verified=done&&deviceResult.graphVerified&&deviceResult.devices?.length;
 const rows=$('hardwareRows'), data=verified?deviceResult.devices.map(d=>({
   name:d.name, status:'普通、通信录音均通过'+(d.modes?.[0]?.rate?' · '+(d.modes[0].rate/1000)+' kHz':'')+(d.modes?.some(m=>m.clockWarnings)?' · 有时钟警告':''),
   bus:d.handsFree?'HFP':'已验证',alreadyAttached:true
 })):[...(adapter?.devices||[])].sort((a,b)=>Number(!!b.candidate)-Number(!!a.candidate));
 const signature=JSON.stringify([data,deviceResult]);
 if(deviceListStamp!==signature){
  deviceListStamp=signature;rows.replaceChildren();
  for(const d of data){
   const row=document.createElement('div'), copy=document.createElement('div'),name=document.createElement('strong'), status=document.createElement('small'), badge=document.createElement('span');
   copy.className='hardwareCopy';name.textContent=d.name;status.textContent=d.status;
   badge.className='deviceBus'+(d.alreadyAttached||d.candidate?' on':'');
   badge.textContent=({'HFP':'蓝牙','ROOT':'虚拟','HDAUDIO':'内置','INTELAUDIO':'内置'})[d.bus]||d.bus||'其他';
   row.title=[d.driver,d.version].filter(Boolean).join(' · ');
   copy.append(name,status);row.append(copy,badge);rows.append(row);
  }
 }
 btn.disabled=!busy&&!done&&(!ready||s.phase!=='idle');
 btn.textContent=busy?'取消检测':done?'完成':!ready?'正在检查…':deviceConfirm==='detach'?'确认撤销适配':deviceConfirm==='attach'?'接入并检测':canAdd?'自动接入新设备':n?(adapter.candidates?'仅回读已接入的 '+n+' 个输入':'开始回读检测'):'重新扫描';
 $('deviceSecondary').hidden=busy||!ready;
 $('deviceVerify').hidden=!canAdd||!n||done||!!deviceConfirm;
 $('deviceRestore').hidden=!canUndo||!!deviceConfirm||done;
 $('deviceRefresh').hidden=(!n&&!canAdd&&!canUndo&&!done);
 $('deviceRefresh').textContent=deviceConfirm?'暂不更改':'重新扫描';
}
let deviceListStamp='';
function beginDevice(command){
 if(s.deviceBusy || devicePending)return;
 devicePending=true; deviceResult=null;deviceConfirm='';drawDevices();send(command);
}
$('devicePrimary').onclick=()=>{
 if(s.deviceBusy||devicePending){send('cancel-device');return}
 if(deviceResult&&!deviceResult.error){dismiss();return}
 if(deviceConfirm){beginDevice('device-'+deviceConfirm);return}
 deviceResult=null;
 if(adapter?.trusted&&adapter?.candidates){deviceConfirm='attach';drawDevices();return}
 if(adapter?.attached)beginDevice('device-verify');else {openDevices();drawDevices()}
};
$('deviceRefresh').onclick=()=>{openDevices();drawDevices()};
$('deviceRestore').onclick=()=>{deviceResult=null;deviceConfirm='detach';drawDevices()};
$('deviceVerify').onclick=()=>beginDevice('device-verify');
$('manage').onclick=$('manageInputs').onclick=()=>show('devices');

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
  return {text:'普通话 · 本人音色可用于英语和西语'};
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
 $(id).onclick=()=>send(s.personal?'voice:system':'voice:personal');
 const link=document.createElement('button');
 link.id=status+'Download';link.className='voiceFetch';link.hidden=true;
 link.onclick=()=>send('voice:personal');
 $(status).after(link);
}
function renderVoice(feedback,busy){
 app.classList.toggle('hasVoice',!!s.universal);
 const {canMatch,target,baseVoice}=languages();
 $('voiceLabel').textContent=$('trialVoiceLabel').textContent=canMatch?'本人音色':target+'语音包';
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
  button.setAttribute('aria-checked',canMatch&&!!s.personal);
  button.title=busy?'本句结束后可更改音色':s.personal?'关闭后，下一句使用'+baseVoice:!s.personalReady?feedback.text:s.profileMs?'使用已保存的样音合成'+target:'录制样音并开启本人音色';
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
 const enabled=!!s.universal, manual=s.pttKey&&s.pttKey!=='off', busy=s.phase!=='idle'||s.deviceBusy;
 const {to,canMatch,target,baseVoice,callouts}=languages();
 $('fixedVoice').hidden=enabled;
 $('openProfile').hidden=!enabled;
 $('openOutput').hidden=!enabled;
 if(!enabled)return;
 $('openProfile').disabled=!!busy;
 $('profileSummary').textContent=(canMatch?'':'英语和西语 · ')+(s.profileMs?'试听与重录':s.profileInvalid?'重新录制':'录制样音');
 $('outputSummary').textContent=(canMatch?s.personal?'本人音色':baseVoice:target+'语音包')+' · '+(manual?s.pttKey:'自动');
 if(panel!=='output')return;
 $('outputHeading').textContent=target+'音色';
 $('voiceChoices').hidden=!canMatch;
 $('baseVoiceName').textContent=baseVoice;
 $('baseVoiceInfo').textContent=to==='es'?'西班牙口音':'响应更快';
 $('localVoice').hidden=canMatch;
 $('localVoice').querySelector('span').textContent=target+'语音包';
 for(const button of document.querySelectorAll('[data-voice]')){
  const personal=button.dataset.voice==='personal', selected=personal===!!s.personal;
  button.classList.toggle('picked',selected);
  button.setAttribute('aria-pressed',selected);
  button.disabled=!canMatch||!!busy||(personal&&!s.personalReady&&!s.personalDownload);
 }
 $('voiceReady').textContent=s.personalReady?(s.profileMs?'已录制':'录制样音'):s.personalDownload?'下载音色':'请修复安装';
 const standard=to==='es'?'使用内置的西班牙语音色。':'使用 Windows 英语语音，适合快速报点。';
 $('voiceHelp').textContent=!canMatch?'中文使用普通话语音。切回英语或西班牙语后，可继续使用本人音色。':
  !s.personalReady&&s.personalDownload?'选择「本人音色」下载'+target+'音色模型。已有样音可以继续使用。':
  s.personal?'英语和西班牙语共用一份样音。合成成功后直接使用，失败时改用'+baseVoice+'。可在「我的音色」中试听、重录或删除。':
  standard+(!s.personalReady?'当前未找到完整的音色模型。':s.profileMs?'开启「本人音色」即可使用已保存的样音，无需重录。':'录制一次样音，就能用本人音色说英语和西班牙语。');
 $('gameKey').value=s.pttKey||'off';
 $('gameKey').disabled=!!busy;
 $('terms').disabled=!callouts||!!busy||!s.termsReady;
 $('terms').querySelector('small').textContent=!callouts?'仅中文转英语':s.termsReady?'常用报点':'未安装模型';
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
 $('profileDetail').textContent=deleting?'英语和西班牙语都将停用本人音色':ready?
    duration+(reviewing?' · 尚未保存':' · 已在本机加密保存'):
    opening?'看到「正在录制」后再说话':recording?'读完可以提前结束，10 秒后自动停止':finishing?'正在检查时长和音量':'找个安静的地方，自然说话约 8 到 10 秒';
 $('recordCard').hidden=deleting||ready;
 $('profileReview').hidden=!ready;
 $('profileExample').textContent=s.exampleText||'';
 $('profileExample').lang=to==='es'?'es':'en';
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
    ready?(reviewing?'英语和西班牙语共用这段样音。'+(saved?'新样音会替换旧样音。':'样音由当前 Windows 账户加密。'):'日常翻译只读取这段样音，不保存新的发言。')+'试听只在本机播放。':
    (s.pausedLive?'翻译已暂停，退出后自动恢复。':'')+'请先结束通话，只录自己的声音。点「保存并开启」后，样音才会加密保存在本机。';
 $('profilePrivacy').textContent=privacy+(!canMatch&&!deleting?'中文输出仍使用普通话语音。':'');
 const message=s.error||(!s.personalReady?(s.personalDownload?'请先返回主界面，点击「本人音色」下载语音模型。':'音色组件不完整，请修复安装后重试。'):s.profileInvalid&&!reviewing&&!deleting?'原样音无法读取，请重新录制或删除。':'');
 $('profileAlert').hidden=!message;$('profileAlert').textContent=message;
 const main=$('profileMain');
 main.disabled=finishing||audition||(!deleting&&!s.personalReady&&(!ready||reviewing));
 main.querySelector('span').textContent=deleting?'确认删除':reviewing?'保存并开启':ready?'完成':opening?'取消录制':recording?'结束录制':finishing?'正在检查录音':'开始录制';
 main.querySelector('use').setAttribute('href',deleting||opening?'#x':ready?'#check':'#mic');
 $('profileRetry').hidden=!ready||busy||!s.personalReady;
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
 $('manage').hidden=!s.universal;
 if(panel==='devices')drawDevices();else $('back').disabled=false;
 const pilot=!!s.pilot, physical=!!s.universal;
 const {from,to,source,target}=languages();
 const direction=source+' → '+target;
 const gameKey=physical&&s.pttKey&&s.pttKey!=='off'?s.pttKey:'';
 const mic=physical?(s.mic||'实体麦克风'):'Star Y360';
 const total=Number(s.inputCount)||0;
 const live=s.mode==='global',busy=s.phase!=='idle',bypass=s.bypass||[],clients=s.connected||[];
 const feedback=voiceFeedback(s);
 renderVoice(feedback,busy||s.deviceBusy);
 const waiting=Number(s.waitingCount)||0, standby=physical&&live&&!total;
 const waitingApp=standby&&waiting>0;
 const standbyLabel=waitingApp?'等待录音应用':'等待麦克风连接';
 const standbyGuide=waitingApp?'游戏或录音机使用蓝牙麦克风时，会自动接入':'蓝牙麦克风已断开，重新连接后会自动恢复';
 const attached=physical?(standby?(waitingApp?'蓝牙待命':'等待连接'):waiting?`${total} 个接入 · 蓝牙待命`:`已接入 ${total} 个输入`):mic;
 const first=arr=>arr.length>1?arr[0]+' 等 '+arr.length+' 个应用':arr[0]||'';
 const direct=first(bypass),connected=first(clients);
 const issue=pilot&&s.mode==='off'?s.endpointIssue||'':'';
 const risk=direct?direct+' 正在使用其他麦克风，可能传出原声':s.inputMuted?'当前麦克风已静音或输入音量为零':s.pairedOutputFailed?'耳机防卡顿未启动，录音可能断续':s.checkError||'';
 if(pilot){
   $('keyGuide').textContent=gameKey?'按住翻译键说'+source+'，松开后按住游戏发言键 '+gameKey+'，直到'+target+'发完。仅接入的麦克风能发送译音。':physical?'按住说'+source+'，松开发送'+target+'。已接入的麦克风共用一句译音，RAW 或独占录音仍可能传出原声。':'在任意窗口按住按键说中文，松开后送出英语。仅处理启用了相关音效的 Star Y360 录音流。';
   $('privacyGuide').textContent=physical?'日常翻译不保存录音。只有你确认的样音会加密保存在本机。蓝牙按需接入，有线麦克风指示灯可能常亮。退出后保留音效组件。':'只在按住时暂存语音，本地翻译，不保存录音。此版占用系统音效位置。退出后仍会保留组件，可能影响 Windows 通话降噪。';
   $('trialGuide').textContent=s.outputError||'仅本机试听，其他应用仍会收到原声。';
   $('version').textContent=physical?'zhiyin · 0.2.0 预览版 · Windows x64':'zhiyin · Star Y360 测试版 · Windows 11';
   $('hold').hidden=false;
   $('routeRow').hidden=physical;
   $('inspectInputs').hidden=!physical;
   $('attachedCount').textContent=live?(physical?attached:`${total} 个麦克风`):'查看设备';
   $('routeLabel').textContent='处理方式';
   $('routeValue').textContent=live?'麦克风音效':issue?'音效未启用':'已关闭';
   $('sessionLabel').textContent='正在使用';
 }

 app.dataset.mode=s.mode;app.dataset.phase=s.phase;app.dataset.warning=!!risk;app.dataset.standby=standby;
 $('headline').textContent=standby?standbyLabel:live?(phaseNames[s.phase]||'原声直通'):issue?'语音翻译未启用':'语音翻译已关闭';
 if(physical&&live&&!standby&&s.phase==='thinking'&&feedback.short)$('headline').textContent=s.voice?.stage==='ready'?'译音已就绪':'正在合成语音';
 if(live&&!busy&&s.inputMuted)$('headline').textContent='麦克风已静音';
 $('toggle').querySelector('span').textContent=live?'关闭翻译':issue?'重试开启':'开启翻译';
 if(live&&s.phase==='waiting')$('headline').textContent='请按住 '+gameKey+' 发言';
 if(s.reconnecting){$('headline').textContent=s.retryPaused?'麦克风暂不可用':'等待麦克风重连';$('toggle').querySelector('span').textContent='停止等待';}
 else if(physical&&issue&&!live){$('toggle').querySelector('span').textContent='重新连接麦克风';}
 $('toggle').setAttribute('aria-pressed',live||!!s.reconnecting);
 $('toggle').disabled=$('miniPower').disabled=!!s.installing;
 $('miniStatus').textContent=live?(risk?(pilot?'检查麦克风状态':'有应用未接入'):s.error?'请检查麦克风':standby?standbyLabel:phaseNames[s.phase]||'原声直通 · 按住翻译'):issue?(physical?'麦克风未接入':'Star Y360 · 未启用'):s.error?'翻译已暂停':'翻译已关闭';
 if(s.reconnecting)$('miniStatus').textContent=s.retryPaused?'等待设备变化':'等待麦克风重连';
 if(physical&&live&&!risk&&!s.error&&!standby&&feedback.short){
    $('miniStatus').textContent=busy?(s.phase==='speaking'?'发送中 · ':'')+feedback.short:'原声直通 · '+feedback.short;
    $('miniStatus').title=feedback.text;
 }else $('miniStatus').title='';
 if(live&&gameKey&&!risk&&!s.error&&s.phase==='waiting')$('miniStatus').textContent='请按住 '+gameKey+' 发送';
 if(live&&gameKey&&!risk&&!s.error&&s.phase==='speaking')$('miniStatus').textContent='发送中 · 按住 '+gameKey;
 $('try').disabled=!!s.installing;
 $('testLabel').textContent=live?'麦克风状态':pilot?'本机试听':s.needsRepair?'恢复日常音频':'本机试听';
 $('try').querySelector('use').setAttribute('href',live?'#talk':'#phones');
 $('clientHint').textContent=pilot?(live?(risk?'请检查':connected?connected+' 正在使用':attached):'麦克风或示例'):live?(risk?(direct?direct+' 未接入':'暂时无法确认'):connected?connected+' 已接入':'已就绪'):'';
 $('clientHint').className='spacer '+(risk?'warn':connected&&!pilot?'online':'');
 $('shortcut').querySelector('.key').textContent=keyName(s.key);$('shortcut').disabled=busy;
 for(const el of document.querySelectorAll('[data-key]')){
   el.classList.toggle('picked',Number(el.dataset.key)===s.key);el.disabled=busy;
 }
 const warned=(s.retryPaused?'重连未成功，设备变化后再试。也可停止等待后重新开启。':s.reconnecting?'连接变化，上一句已取消。松开按键后自动重试。':'')||issue||s.recovery||risk||s.error||s.portError||(!pilot&&s.needsRepair?'系统正在使用虚拟线，点击查看设备':'')||(!s.engine?'找不到离线模型，请重新解压完整安装包':'');
 const during={listening:'已暂停原声，松开后翻译',thinking:'已恢复原声，译音将在准备好后发出',speaking:'正在发送英语，按住可开始下一句'};
 const pilotFoot={listening:'正在收音，松开后翻译',thinking:physical&&feedback.short?'原声已恢复，译音就绪后自动发送':'正在本机翻译，原声已恢复',speaking:'正在发送'+target+'，按住可开始下一句'};
 const pttHint=live&&gameKey&&!standby?({idle:'按住翻译键说话，松开后按住 '+gameKey+' 发送',thinking:'正在翻译，请按住游戏发言键 '+gameKey,waiting:'请在 8 秒内按住 '+gameKey+'，直到发送完成',speaking:'请继续按住 '+gameKey+'，直到发送完成'})[s.phase]:'';
 const foot=warned||pttHint||s.outputError||(standby?standbyGuide:pilot?(live?pilotFoot[s.phase]||'按住说'+source+'，松开后发送'+target:physical?'本地翻译 · 不更改系统默认设备':'Star Y360 · 不更改系统默认设备'):live?during[s.phase]||'平时传原声，按住说中文，松开发英语':s.installing?'正在准备虚拟麦克风…':'本地处理，录音不保存');
 $('foot').textContent=foot;$('foot').title=foot;
 const footer=$('foot').parentElement;
 footer.classList.toggle('warn',!!warned||!!s.outputError);
 const offerPack=physical&&!busy&&!s.deviceBusy&&!s.installing&&s.missing?.includes(to);
 $('packCurrent').textContent='下载'+target+'语言包';
 $('packCurrent').hidden=!offerPack;
 $('foot').hidden=!!offerPack;
 footer.querySelector('svg').style.display=(live||warned||offerPack)?'none':'block';
 $('model').textContent=offerPack?target+'语言包待下载':s.engine?direction+' · 就绪':'未找到模型';
 $('device').textContent=s.mic||'系统默认'; $('device').title=s.mic||'';
 $('player').textContent=s.player||'系统默认'; $('player').title=s.player||'';
 if(pilot){
   $('connectLabel').textContent=live?(risk?'请检查':standby?'待命中':'已开启'):issue?'查看原因':'已关闭';
 }else{
 $('connectLabel').textContent=live?(risk?'有应用未接入':'已开启'):s.needsRepair?'恢复日常音频':s.portError?'检查虚拟线':s.cable?'虚拟麦克风就绪':'首次设置';
 renderRepair();
 $('cableTitle').textContent=s.cable?'虚拟麦克风已就绪':'首次需要虚拟麦克风';
 $('cableHint').textContent='开启后，zhiyin 会将系统默认输入切到 CABLE Output，关闭时恢复。扬声器保持不变。';
 $('cableDetail').textContent=s.installing?'正在下载并校验。请在官方窗口确认安装，完成后可能需要重启。':setupMessage||(s.cable?'使用默认输入的应用可以接收译音。直接使用实体麦克风的应用仍会收到原声。':'在官方窗口选择 Install Driver。安装前会记住当前设备，安装后会尝试自动恢复。可能需要重启。');
 $('install').textContent=s.cable?'开启翻译':s.installing?'正在准备…':'打开官方安装程序';
 $('install').disabled=!!s.installing||!!s.portError;$('local').disabled=!!s.installing;
 if(s.portError){$('cableTitle').textContent='虚拟线连接不完整';$('cableHint').textContent=s.portError;$('cableDetail').textContent='已检测到驱动，无需重复安装。';$('install').textContent='等待设备就绪';}
 }
 $('liveSource').textContent=$('liveSource').title=standby?(waitingApp?'蓝牙麦克风待命':'等待重新连接'):s.mic||'系统默认';
 $('listeners').textContent=$('listeners').title=!live?'未监测':s.checkError?'暂时无法确认':clients.join('、')||'暂未检测到应用';
 $('liveWarning').hidden=!risk;
 $('liveWarning').textContent=bypass.length?bypass.join('、')+' 正在使用其他麦克风，按住时也可能传出原声。':risk;
 $('liveState').textContent=issue?'无法开启':s.error?'翻译提示':standby?standbyLabel:busy?phaseNames[s.phase]:live?'最近译文':'麦克风状态';
 $('liveText').textContent=issue||s.error||(standby?standbyGuide+'。':'')||s.text||(!live?'语音翻译已关闭。':s.phase==='listening'?'请说'+source+'，松开后翻译。':s.phase==='thinking'?'正在本机翻译…':'按住'+keyName(s.key)+' 说一句'+source+'试试。');
 $('liveGuide').textContent=physical?(standby?'待命时 zhiyin 不打开蓝牙麦克风。开始录音后，确认这里显示了声音来源，再按住发言。':live?'仅处理已接入的麦克风。上方列出使用它们的应用，RAW、独占或关闭音效时仍可能传出原声。':'开启后会自动连接已适配的麦克风。未接入的设备照常传出原声。'):pilot?(live?'正在使用 Star Y360 的应用会列在这里。关闭音效、RAW 或独占录音的应用仍可能收到原声。':'该版本只处理 Star Y360 的麦克风音效。启用前，各应用会照常收到原声。返回主界面可用自己的声音或示例试听。'):risk?'先停止录音再重新开始。若仍未接入，请在该应用中选择默认输入或 CABLE Output。':'已接入的应用平时收到原声，按住时原声暂停，松开后收到英语。固定使用实体麦克风的应用仍会收到原声。';
 if(physical&&s.phase==='thinking'&&feedback.short&&!s.error&&!standby){
    $('liveState').textContent=$('headline').textContent;
    if(!s.text)$('liveText').textContent=target+'已译好，正在准备声音…';
 }
 if(pttHint&&!risk)$('liveGuide').textContent=pttHint+'。切换窗口会取消本句。';
 $('liveOff').textContent=live?'关闭翻译':'返回';
 if(panel==='test'){
    $('boxMode').textContent=s.error?'未完成':s.phase==='listening'?'松开后翻译':demo?exampleLines[from]:busy?(s.phase==='speaking'?'正在本机播放':phaseNames[s.phase]):s.text?target+'译文':'按住下方按钮说'+source;
    $('transcript').textContent=s.error||s.text||(s.phase==='thinking'?'正在本机翻译…':s.phase==='listening'?'我在听…':'松开后，这里会显示'+target+'译文。');
    if(pilot){
       if(!busy&&(s.mode!=='test'||(!s.error&&!s.text))){
          $('boxMode').textContent=physical?direction+' · 最长 15 秒':'Star Y360 · 最长 15 秒';
          $('transcript').textContent='按住下方按钮或'+keyName(s.key)+'，看到“正在聆听”后说'+source+'。';
       }else if(s.phase==='opening'){
          $('boxMode').textContent=physical?'正在打开麦克风':'正在打开 Star Y360';
          $('transcript').textContent='请继续按住，等麦克风就绪。';
       }else if(s.phase==='listening'){
          $('boxMode').textContent='正在聆听';
          $('transcript').textContent='请说'+source+'，松开后试听'+target+'。';
       }else if(s.phase==='finishing'){
          $('boxMode').textContent='录音结束';
          $('transcript').textContent='正在准备翻译…';
       }
    }
    if(physical&&s.voice?.demo&&!s.error)$('boxMode').textContent='内置例句 · '+exampleLines[from];
    if(physical&&s.phase==='thinking'&&feedback.short){
       if(!s.voice?.demo)$('boxMode').textContent='本机试听 · '+direction;
       $('transcript').textContent=target+'已译好，正在准备声音…';
    }
    $('hold').disabled=(pilot&&s.mode!=='test')||s.phase==='finishing'||s.phase==='thinking'||s.phase==='speaking';
    $('hold').querySelector('span').textContent=s.phase==='opening'?'请继续按住':s.phase==='listening'?'松开翻译':'按住说话';
    $('sample').disabled=pilot&&s.mode!=='test';
    $('sample').querySelector('span').textContent=busy?(s.phase==='speaking'?'停止播放':'取消'):physical?'试听内置例句':'试听示例';
    $('sample').querySelector('use').setAttribute('href',busy?'#x':'#play');
 }
 if(s.phase!=='listening'){
    $('meter').style.transform='scaleX(0)';bars.forEach(b=>b.style.transform='');
 }
}
window.receive=v=>{
 if(v.deviceListChanged){refreshChangedDevices();return}
 if(v.adapterPending){adapter=null;drawDevices();return}
 if(v.adapter){adapter=v.adapter;drawDevices();return}
 if(v.deviceResult){devicePending=false;deviceResult=v.deviceResult;drawDevices();return}
 if(v.deviceBusy)devicePending=false;
 if(v.inventory){listInputs(v.inventory);return}
 if(v.repaired){dismiss();return}
 if('show'in v){setupMessage='';show(v.show);return}
 if('level'in v){
    if(panel==='enroll'){if(s.phase==='listening')profileMeter(v);return}
    $('meter').style.transform='scaleX('+Math.max(.015,v.level/100)+')';
    bars.forEach((b,i)=>b.style.transform='scaleY('+(.5+v.level*.013*(1+Math.sin(i*3+v.ms/130)*.35))+')');
    $('boxMode').textContent='正在聆听  '+(v.ms/1000).toFixed(1)+' s';return
 }
 if(v.setupDone){setupMessage=v.found?'安装成功。开启翻译后，使用默认输入的应用就能接收译音。':v.error||'安装可能已取消，或需重启电脑后再试。';return}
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
 const scopeChanged=panel==='inputs'&&(v.mode!==s.mode||v.inputRevision!==s.inputRevision||v.mic!==s.mic||v.inputCount!==s.inputCount);
 s=v;render();
 if(scopeChanged)inspectInputs(true);
};
$('titlebar').onpointerdown=e=>{if(e.button===0&&!e.target.closest('button'))send('drag')};
for(const id of ['close','minimize','compact'])$(id).onclick=()=>send(id);
$('toggle').onclick=$('miniPower').onclick=()=>{
 if(s.mode==='global'||s.reconnecting){send('stop');return}
 send('enable')
};
$('settings').onclick=()=>{send('sync');show('prefs')};
$('shortcut').onclick=()=>show('keys');
$('try').onclick=()=>show(s.mode==='global'?'live':!s.pilot&&s.needsRepair?'repair':'test');
$('back').onclick=$('veil').onclick=dismiss;
$('connection').onclick=()=>{setupMessage='';show(s.pilot||s.mode==='global'?'live':s.needsRepair?'repair':'setup')};
$('noChange').onclick=dismiss;
$('restore').onclick=()=>{
 if(!s.needsRepair){dismiss();send('enable');return}
 $('restore').disabled=true;
 send('repair:'+JSON.stringify({known:repairKnown,input:$('choose-input')?.value,output:$('choose-output')?.value}));
};
$('local').onclick=()=>show('test');
$('inspectInputs').onclick=()=>show('inputs');
$('refreshInputs').onclick=inspectInputs;
$('inputsBack').onclick=()=>show('live');
$('liveOff').onclick=()=>{if(s.mode==='global')send('stop');dismiss()};
$('install').onclick=()=>{if(s.cable){dismiss();send('enable')}else{setupMessage='';send('install')}};
for(const el of document.querySelectorAll('[data-key]'))el.onclick=()=>{send('key:'+el.dataset.key);dismiss()};
$('sample').onclick=()=>{if(s.phase!=='idle'){demo=false;held=false;send('cancel')}else{demo=true;send('demo')}};
function startHold(){if(!held&&panel==='test'&&s.phase==='idle'&&(!s.pilot||s.mode==='test')){demo=false;held=true;send('press')}}
function release(){if(held){held=false;send('release')}}
$('hold').onpointerdown=e=>{if(e.button===0&&e.isPrimary){e.currentTarget.setPointerCapture(e.pointerId);startHold()}};
$('hold').onpointerup=release;
$('hold').onlostpointercapture=$('hold').onpointercancel=$('hold').onblur=()=>{if(held){held=false;send('cancel')}};
$('hold').onkeydown=e=>{if(e.code==='Space'||e.code==='Enter'){e.preventDefault();if(!e.repeat)startHold()}};
$('hold').onkeyup=e=>{if(e.code==='Space'||e.code==='Enter')release()};
document.onkeydown=e=>{if(e.key==='Escape'&&!packDialog.open){if(panel)dismiss();else if(s.phase!=='idle')send('cancel');else if(compact)send('compact')}};
window.onblur=()=>{
 if(s.pilot&&(panel==='test'||panel==='enroll')){held=false;demo=false;send('preview-blur')}
 else if(held){held=false;send('cancel')}
};
document.oncontextmenu=e=>e.preventDefault();
send('sync');
