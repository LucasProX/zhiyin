//! Build-only visual regression harness. Captures only our own WebView surface.
use super::UiEvent;
use std::{thread, time::Duration};
use tao::event_loop::EventLoopProxy;
use webview2_com::{
    CapturePreviewCompletedHandler,
    Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
};
use windows::{
    core::HSTRING,
    Win32::{
        System::Com::{STGM_CREATE, STGM_SHARE_EXCLUSIVE, STGM_WRITE},
        UI::Shell::SHCreateStreamOnFileEx,
    },
};
use wry::WebViewExtWindows;
pub fn run(proxy: EventLoopProxy<UiEvent>) {
    thread::spawn(move || {
        // This profile renders the fixture states only. Never start an audio
        // client, launch the installer or trigger a real translation in preview.
        if cfg!(feature = "universal") && std::env::var("LILT_PACK_PREVIEW").as_deref() == Ok("1") {
            for (ms, action) in [
                (900, "qa-public-home"),
                (450, "qa-zhiyin"),
                (130, "qa-pack-init"),
                (430, "qa-pack-ask"),
                (90, "qa-pack-start"),
                (360, "qa-pack-loading"),
                (90, "qa-pack-error"),
                (330, "qa-pack-retry"),
                (300, "close"),
            ] {
                thread::sleep(Duration::from_millis(ms));
                let _ = proxy.send_event(UiEvent::Action(action.into()));
            }
            return;
        }
        if cfg!(feature = "star-pilot") {
            for (ms, action) in [
                (900, "qa-main"),
                (80, "qa-voice-init"),
                (250, "qa-voice-disabled"),
                (80, "qa-voice-toggle"),
                (440, "qa-voice-enroll"),
                (80, "qa-voice-recording-set"),
                (330, "qa-voice-recording"),
                (80, "qa-voice-take"),
                (380, "qa-voice-review"),
                (80, "qa-voice-save"),
                (350, "qa-voice-enabled"),
                (70, "qa-voice-start"),
                (330, "qa-voice-matching"),
                (70, "qa-voice-finish"),
                (350, "qa-voice-matched"),
                (70, "qa-voice-fail"),
                (320, "qa-voice-fallback"),
                (80, "qa-voice-mini-open"),
                (360, "qa-voice-mini"),
                (100, "qa-voice-mini-close"),
                (250, "qa-voice-mini-closed"),
                (70, "qa-voice-details"),
                (440, "qa-voice-live"),
                (80, "qa-voice-try"),
                (430, "qa-voice-trial"),
                (90, "qa-voice-example"),
                (310, "qa-voice-demo"),
                (70, "qa-voice-trial-toggle"),
                (340, "qa-voice-end"),
                (120, "qa-voice-dismiss-test"),
                (160, "qa-voice-open-saved"),
                (440, "qa-voice-saved"),
                (70, "qa-voice-redo"),
                (240, "qa-voice-redo-cancel"),
                (220, "qa-voice-remove"),
                (330, "qa-voice-delete"),
                (70, "qa-voice-keep"),
                (210, "qa-voice-remove-again"),
                (210, "qa-voice-confirm"),
                (320, "qa-voice-complete"),
                (120, "qa-voice-restore"),
                (220, "qa-voice-reset"),
                (100, "qa-start"),
                (500, "qa-enabled"),
                (80, "qa-pref-open"),
                (500, "qa-prefs"),
                (100, "qa-back"),
                (200, "qa-connected"),
                (510, "qa-live"),
                (100, "qa-bypass-open"),
                (330, "qa-bypass"),
                (120, "qa-inputs-open"),
                (380, "qa-inputs"),
                (100, "qa-hfp-join"),
                (450, "qa-hfp-active"),
                (100, "qa-hfp-paired-on"),
                (420, "qa-hfp-paired"),
                (100, "qa-hfp-leave"),
                (420, "qa-hfp-idle"),
                (100, "qa-back"),
                (150, "qa-hfp-wait"),
                (380, "qa-hfp-waiting"),
                (100, "qa-hfp-status"),
                (420, "qa-hfp-detail"),
                (80, "qa-back"),
                (80, "qa-device-open"),
                (420, "qa-devices"),
                (70, "qa-device-headset-open"),
                (360, "qa-device-headset"),
                (75, "qa-device-ok"),
                (330, "qa-success"),
                (75, "qa-device-error"),
                (330, "qa-check-error"),
                (75, "qa-back"),
                (75, "qa-output-open"),
                (420, "qa-output"),
                (75, "qa-output-default"),
                (300, "qa-output-auto"),
                (75, "qa-back"),
                (75, "qa-ptt"),
                (420, "qa-waiting"),
                (70, "qa-retry"),
                (420, "qa-reconnect"),
                (200, "qa-stop"),
                (300, "close"),
            ] {
                if (action.starts_with("qa-inputs")
                    || action.starts_with("qa-hfp")
                    || action.starts_with("qa-voice")
                    || [
                        "qa-device",
                        "qa-success",
                        "qa-check-error",
                        "qa-output",
                        "qa-ptt",
                        "qa-waiting",
                        "qa-retry",
                        "qa-reconnect",
                    ]
                    .iter()
                    .any(|prefix| action.starts_with(prefix)))
                    && !cfg!(feature = "universal")
                {
                    continue;
                }
                thread::sleep(Duration::from_millis(ms));
                let _ = proxy.send_event(UiEvent::Action(action.into()));
            }
            return;
        }
        for (ms, action) in [
            (1400, "qa-main"),
            (320, "qa-open"),
            (670, "qa-test"),
            (220, "qa-demo"),
            (1650, "qa-result"),
            (280, "qa-setup-open"),
            (650, "qa-setup"),
            (270, "qa-back"),
            (200, "qa-pref-open"),
            (550, "qa-prefs"),
            (200, "qa-back"),
            (240, "qa-repair-open"),
            (680, "qa-repair"),
            (200, "qa-repair-close"),
            (350, "qa-start"),
            (770, "qa-enabled"),
            (150, "qa-connected"),
            (460, "qa-live"),
            (170, "qa-bypass-open"),
            (480, "qa-bypass"),
            (200, "qa-back"),
            (300, "qa-notice"),
            (270, "qa-stop"),
            (270, "compact"),
            (680, "qa-compact"),
            (320, "close"),
        ] {
            thread::sleep(Duration::from_millis(ms));
            let _ = proxy.send_event(UiEvent::Action(action.into()));
        }
    });
}
#[cfg(feature = "universal")]
static HFP_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "universal")]
static HFP_PAIRED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn action(view: &wry::WebView, action: &str) {
    #[cfg(feature = "universal")]
    if matches!(action, "qa-hfp-paired-on" | "qa-hfp-join" | "qa-hfp-leave") {
        HFP_PAIRED.store(
            action == "qa-hfp-paired-on",
            std::sync::atomic::Ordering::Release,
        );
    }
    #[cfg(feature = "universal")]
    if matches!(action, "qa-hfp-join" | "qa-hfp-leave") {
        HFP_ACTIVE.store(
            action == "qa-hfp-join",
            std::sync::atomic::Ordering::Release,
        );
    }
    let script = match action {
        "qa-public-home" => r#"
            receive({...s,universal:true,pilot:true,mode:'global',phase:'idle',from:'zh',to:'en',
                mic:'USB 麦克风',inputCount:1,waitingCount:0,connected:[],bypass:[],inputRevision:1,
                missing:[],personalReady:true,personal:true,profileMs:8000,engine:true,
                endpointIssue:'',error:'',text:'',voice:{stage:'idle'}});
        "#,
        // Render directly in the WebView. Even the dialog buttons only
        // change this fixture; no pack:* request reaches the session.
        "qa-pack-init" => r#"
            (() => {
                const drawFixture = window.receive;
                const fixture = {...s,universal:true,pilot:true,mode:'off',phase:'idle',from:'zh',to:'en',
                    missing:['es'],personalReady:true,personal:true,profileMs:8000,
                    installing:false,deviceBusy:false,error:'',voice:{stage:'idle'}};
                const pack = {title:'西班牙语语言包',parts:'翻译引擎、默认语音',mb:41,pct:0,message:''};
                window.previewPack = (phase,pct=0,message='') =>
                    drawFixture({...fixture,pack:phase?{...pack,phase,pct,message}:null});
                window.receive = () => {};
                $('packInstall').onclick = () => window.previewPack('loading',42);
                $('packCancel').onclick = () => window.previewPack(null);
                $('packDialog').oncancel = e => {e.preventDefault();window.previewPack(null)};
                window.previewPack('ask');
            })();
        "#,
        "qa-pack-start" => "window.previewPack('loading',42)",
        "qa-pack-error" => "window.previewPack('failed',42,'网络连接中断，请检查网络后重试。')",
        // Toggle through the real session IPC in the preview profile (no write
        // to delivery.json). All speech and playback states below are fixtures.
        "qa-voice-init" => "window.originalVoice=s;send('voice:system')",
        "qa-voice-toggle" => r#"
            window.voiceOK=!s.personal && $('voiceSwitch').getAttribute('aria-checked')==='false';
            $('voiceSwitch').click();
        "#,
        "qa-voice-recording-set" => r#"
            window.voiceOK &&= panel==='enroll' && s.enrolling && !s.personal && !s.profileMs && !$('recordCard').hidden
                && $('profileMain').textContent.includes('开始录制') && $('sheet').scrollHeight<=$('sheet').clientHeight;
            receive({...s,phase:'listening'});
            for(let j=0;j<43;j++)receive({level:28+17*Math.sin(j*.4)+22*Math.cos(j*1.5),ms:3000+j*50});
        "#,
        "qa-voice-take" => r#"
            window.voiceOK &&= $('profileTime').textContent.includes('5.1') && $('profileMain').textContent.includes('结束录制');
            send('profile:fixture');
        "#,
        "qa-voice-save" => r#"
            window.voiceOK &&= s.draftMs>=3000 && !s.profileMs && !$('profileReview').hidden && !$('listenEnglish').disabled;
            $('profileMain').click();
        "#,
        "qa-voice-start" => r#"
            window.voiceOK &&= !panel && s.personal && s.profileMs>=3000 && $('voiceSwitch').getAttribute('aria-checked')==='true';
            receive({...s,mode:'global',inputCount:1,waitingCount:1,phase:'thinking',voice:{stage:'matching'}});
        "#,
        "qa-voice-finish" => r#"
            window.voiceOK &&= $('voiceSwitch').disabled && $('voiceStatus').textContent==='正在合成本人音色';
            receive({...s,phase:'idle',text:'Two on the left.',voice:{stage:'ready',source:'personal'}});
        "#,
        "qa-voice-fail" => r#"
            window.voiceOK &&= !$('voiceSwitch').disabled && $('voiceStatus').dataset.tone==='matched';
            receive({...s,pttKey:'CapsLock',voice:{stage:'ready',source:'fallback',reason:'合成音量过低'}});
        "#,
        "qa-voice-mini-open" => "send('compact')",
        "qa-voice-mini-close" => r#"
            window.voiceOK &&= compact && $('miniStatus').textContent.includes('系统音色')
              && $('miniStatus').scrollWidth<=$('miniStatus').clientWidth;
            send('compact');
        "#,
        "qa-voice-mini-closed" => "window.voiceOK &&= !compact",
        "qa-voice-details" => r#"
            const note=$('voiceStatus');
            window.voiceOK &&= note.dataset.tone==='warn' && note.textContent.includes('系统音色') && note.textContent.includes('合成音量过低')
              && note.scrollWidth<=note.clientWidth && $('foot').textContent.includes('CapsLock')
              && $('foot').getBoundingClientRect().bottom<=innerHeight;
            show('live');
        "#,
        "qa-voice-try" => r#"
            window.voiceOK &&= !$('liveVoice').hidden && $('liveVoice').textContent===$('voiceStatus').textContent;
            dismiss();receive({...s,mode:'off',pttKey:'off',text:'',voice:{stage:'idle'}});$('try').click();
        "#,
        "qa-voice-example" => r#"
            window.voiceOK &&= s.mode==='test' && panel==='test';
            receive({...s,personalReady:true,personal:true,phase:'idle',text:'There are two people on the left. Let’s go together.',voice:{stage:'ready',source:'personal',demo:true}});
        "#,
        "qa-voice-trial-toggle" => r#"
            window.voiceOK &&= $('trialVoiceStatus').textContent.includes('本人音色')
             && $('boxMode').textContent.includes('内置例句') && $('trialVoiceSwitch').getAttribute('aria-checked')==='true';
            $('trialVoiceSwitch').click();
        "#,
        "qa-voice-end" => r#"
            window.voiceOK &&= !s.personal && $('voiceSwitch').getAttribute('aria-checked')==='false'
             && $('trialVoiceSwitch').getAttribute('aria-checked')==='false';
        "#,
        "qa-voice-dismiss-test" => "dismiss()",
        "qa-voice-open-saved" => "show('prefs');$('openProfile').click()",
        "qa-voice-redo" => r#"
            window.voiceOK &&= panel==='enroll' && s.profileMs>0 && !s.draftMs && !s.personal;
            $('profileRetry').click();
        "#,
        "qa-voice-redo-cancel" => r#"
            window.voiceOK &&= !$('recordCard').hidden && s.profileMs>0;
            $('profileCancel').click();
        "#,
        "qa-voice-remove" => "window.voiceOK &&= !$('profileReview').hidden && s.profileMs>0;$('profileDelete').click()",
        "qa-voice-keep" => "window.voiceOK &&= s.deleting && s.profileMs>0;$('profileCancel').click()",
        "qa-voice-remove-again" => "window.voiceOK &&= !s.deleting && s.profileMs>0;$('profileDelete').click()",
        "qa-voice-confirm" => "window.voiceOK &&= s.deleting;$('profileMain').click()",
        "qa-voice-complete" => r#"
            if(window.voiceOK && panel==='prefs' && !s.enrolling && !s.profileMs && !s.personal)send('qa-voice-pass');
        "#,
        "qa-voice-restore" => "dismiss();if(window.originalVoice.personal)send('voice:personal')",
        "qa-voice-reset" => "receive(window.originalVoice)",
        "qa-open" => "document.getElementById('try').click()",
        "qa-demo" => "document.getElementById('sample').click()",
        "qa-setup-open" => {
            "dismiss();if(!s.cable)document.getElementById('toggle').click();else show('setup');"
        }
        "qa-pref-open" if cfg!(feature="star-pilot") => "show('prefs')",
        "qa-pref-open" => "document.getElementById('settings').click()",
        "qa-repair-open" => {
            r#"window.previewSaved=s; s={...s, needsRepair:true, audio:{defaults:[{flow:'input',cable:true,known:null},{flow:'output',cable:true,known:null}],devices:[{flow:'input',physical:true,id:'tester-in',name:'麦克风 (USB)'},{flow:'output',physical:true,id:'tester-out',name:'扬声器 (USB)'}]}};show('repair');"#
        }
        "qa-repair-close" => "dismiss();s=window.previewSaved;render()",
        "qa-start" if cfg!(feature="universal") => "window.previewSaved=s;s={...s,mode:'global',mic:'麦克风 (Star Y360)',inputCount:1,waitingCount:1,inputRevision:1,bypass:[],connected:[],phase:'idle',error:'',text:''};render()",
        "qa-start" => "window.previewSaved=s;s={...s,mode:'global',bypass:[],connected:[],phase:'idle',error:'',text:''};render()",
        "qa-connected" => "s={...s,connected:['录音机'],text:'There are two people on the left. Let’s go together.'};show('live')",
        "qa-inputs-open" => "document.getElementById('inspectInputs').click()",
        "qa-hfp-join" => "receive({...s,inputCount:2,waitingCount:0,inputRevision:2,mic:'耳机式麦克风 (2- 花再 Halo Soundbar)',connected:['录音机'],bypass:[]})",
        "qa-hfp-paired-on" => "receive({...s,inputCount:2,waitingCount:0,inputRevision:12,mic:'耳机 (AirPods Pro - Find My)',connected:['录音机'],bypass:[]})",
        "qa-hfp-leave" => "receive({...s,inputCount:1,waitingCount:1,inputRevision:3,mic:'麦克风 (Star Y360)',connected:[],bypass:[]})",
        "qa-hfp-wait" => "receive({...s,inputCount:0,waitingCount:1,inputRevision:4,mic:'等待应用使用蓝牙麦克风',connected:[],bypass:[],text:''})",
        "qa-hfp-status" => "show('live')",
        "qa-device-open" => r#"receive({...s,mode:'off',phase:'idle',mic:'麦克风 (Star Y360)',inputCount:0,waitingCount:0}); show('devices');receive({adapter:{attached:2,candidates:0,trusted:false,devices:[
            {name:'Star Y360',bus:'USB',status:'保留专用组件',alreadyAttached:true},
            {name:'花再 Halo Soundbar Hands-Free',bus:'HFP',status:'已登记，待回读',alreadyAttached:true},
            {name:'CABLE Output',bus:'ROOT',status:'虚拟输入，不处理'}]}})"#,
        "qa-device-ok" => "receive({deviceResult:{graphVerified:true,translationAndSynthesisMs:751,devices:[{name:'麦克风 (Star Y360)',modes:[{rate:48000}]},{name:'耳机式麦克风 (花再 Halo Soundbar)',handsFree:true,modes:[{rate:16000}]}]}})",
        "qa-device-headset-open" => r#"receive({adapter:{...adapter,candidates:1,note:'当前开发版没有受信任的安装组件，新设备保持原样',devices:[...adapter.devices,
            {name:'AirPods Pro - Find My Hands-Free',bus:'HFP',candidate:true,status:'蓝牙耳麦 · 仅录音端可尝试适配，当前传原声'}]}})"#,
        "qa-device-error" => "receive({deviceResult:{error:'麦克风正在使用中。请结束通话或录音，再重新检测。'}})",
        "qa-output-open" => "receive({...s,personalReady:true,profileMs:8400,termsReady:true,personal:true,pttKey:'CapsLock',gameTerms:true});show('output')",
        "qa-output-default" => "receive({...s,personal:false,pttKey:'off',gameTerms:false})",
        "qa-ptt" => "receive({...s,mode:'global',inputCount:1,pttKey:'V',phase:'waiting'})",
        "qa-retry" => "receive({...s,mode:'off',phase:'idle',reconnecting:true,endpointIssue:'通道已中断'})",
        "qa-bypass-open" => "s={...s,connected:[],bypass:['录音机']};render()",
        "qa-stop" => "dismiss();s=window.previewSaved;render()",
        "qa-back" => "dismiss()",
        _ => "",
    };
    if !script.is_empty() {
        let _ = view.evaluate_script(script);
        return;
    }
    if ![
        "qa-zhiyin",
        "qa-pack-ask",
        "qa-pack-loading",
        "qa-pack-retry",
        "qa-main",
        "qa-voice-disabled",
        "qa-voice-enroll",
        "qa-voice-recording",
        "qa-voice-review",
        "qa-voice-saved",
        "qa-voice-delete",
        "qa-voice-enabled",
        "qa-voice-matching",
        "qa-voice-matched",
        "qa-voice-fallback",
        "qa-voice-mini",
        "qa-voice-live",
        "qa-voice-trial",
        "qa-voice-demo",
        "qa-voice-pass",
        "qa-test",
        "qa-setup",
        "qa-compact",
        "qa-result",
        "qa-prefs",
        "qa-enabled",
        "qa-live",
        "qa-bypass",
        "qa-inputs",
        "qa-hfp-active",
        "qa-hfp-paired",
        "qa-hfp-idle",
        "qa-hfp-waiting",
        "qa-hfp-detail",
        "qa-devices",
        "qa-device-headset",
        "qa-success",
        "qa-check-error",
        "qa-output",
        "qa-output-auto",
        "qa-waiting",
        "qa-reconnect",
        "qa-notice",
        "qa-repair",
    ]
    .contains(&action)
    {
        return;
    }
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".local");
    let _ = std::fs::create_dir_all(&folder);
    let prefix = if cfg!(feature = "universal") {
        "universal-"
    } else if cfg!(feature = "star-pilot") {
        "y360-"
    } else {
        ""
    };
    let file = folder.join(format!("{prefix}{action}.png"));
    unsafe {
        let stream = SHCreateStreamOnFileEx(
            &HSTRING::from(file.as_os_str()),
            (STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE).0,
            0,
            true,
            None,
        )
        .unwrap();
        let cb = CapturePreviewCompletedHandler::create(Box::new(|r| r));
        let _ = view.webview().CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &cb,
        );
    }
}

#[cfg(feature = "universal")]
pub(crate) fn inputs() -> serde_json::Value {
    if HFP_PAIRED.load(std::sync::atomic::Ordering::Acquire) {
        return serde_json::json!({"inputs":[
            {"name":"耳机 (AirPods Pro - Find My)","primary":true,"live":true,"attached":true,"passive":true,"handsFree":true,"pairedSupport":"active"},
            {"name":"麦克风 (Star Y360)","primary":false,"live":true,"attached":true},
            {"name":"CABLE Output (VB-Audio Virtual Cable)","live":false,"attached":false,"status":"暂不支持此输入，保留原声"}
        ]});
    }
    let hfp = HFP_ACTIVE.load(std::sync::atomic::Ordering::Acquire);
    serde_json::json!({"inputs":[
        {"name":"麦克风 (Star Y360)","primary":!hfp,"live":true,"attached":true,"status":"已关联 Y360 兼容组件"},
        {"name":"耳机式麦克风 (2- 花再 Halo Soundbar)","primary":hfp,"live":hfp,"attached":true,"passive":true,"handsFree":true,"status":"蓝牙待命 · 跟随录音应用"},
        {"name":"CABLE Output (VB-Audio Virtual Cable)","live":false,"attached":false,"status":"暂不支持此输入，保留原声"}
    ]})
}
