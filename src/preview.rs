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
/// All paths are simulated. No audio client, setup, or browser launch.
pub fn run(proxy: EventLoopProxy<UiEvent>) {
    thread::spawn(move || {
        let screens = if std::env::var("LILT_CATALOG_PREVIEW").as_deref() == Ok("1") {
            &[
                "catalog-targets",
                "catalog-personal",
                "catalog-search",
                "catalog-inputs",
                "catalog-home",
                "catalog-system",
            ][..]
        } else {
            &["home", "setup", "connected", "status", "missing", "prefs"][..]
        };
        thread::sleep(Duration::from_millis(1000));
        for name in screens {
            let _ = proxy.send_event(UiEvent::Action(format!("qa-{name}-init")));
            thread::sleep(Duration::from_millis(460));
            let _ = proxy.send_event(UiEvent::Action(format!("qa-{name}")));
            thread::sleep(Duration::from_millis(150));
        }
        let _ = proxy.send_event(UiEvent::Action("close".into()));
    });
}
pub fn action(view: &wry::WebView, action: &str) {
    let action = match action {
        "qa-catalog-targets-init" => "qa-catalog-init",
        "qa-catalog-personal-init" => "qa-catalog-filter-init",
        "qa-catalog-inputs-init" => "qa-catalog-input-init",
        _ => action,
    };
    let script=match action {
        "qa-home-init"=>r#"
          (()=>{const receive=window.receive;
          const base={...s,universal:true,virtualMic:true,pilot:false,engine:true,cable:true,cableName:'CABLE Output (VB-Audio Virtual Cable)',key:5,mode:'off',phase:'idle',personal:true,personalReady:true,profileMs:8100,missing:[],pack:null,from:'zh',to:'es',mic:'麦克风 (Star Y360)',player:'扬声器 (USB Audio)',connected:[],bypass:[],text:'',error:'',voice:{stage:'idle'},pttKey:'off'};
          window.fixture=(update={},pane='')=>{if(panel)dismiss();receive({...base,...update});if(pane)receive({show:pane});};
          window.receive=()=>{};window.fixture();})();
        "#,
        "qa-setup-init"=>"window.fixture({mode:'global',bypass:['Steam']},'setup')",
        "qa-connected-init"=>"window.fixture({mode:'global',connected:['Steam']},'setup')",
        "qa-status-init"=>"window.fixture({mode:'global',connected:['Steam'],bypass:['KOOK'],text:'Hola, ¿cómo estás?',voice:{stage:'ready',source:'personal'}},'live')",
        "qa-missing-init"=>"window.fixture({cable:false,portError:'未检测到 VB-CABLE 虚拟麦克风'},'setup')",
        "qa-prefs-init"=>"window.fixture({},'prefs')",
        "qa-catalog-init" => r#"
            (() => {
                const draw = window.receive;
                const base = {...s,universal:true,pilot:false,virtualMic:true,cable:true,mode:'off',phase:'idle',from:'zh',to:'en',
                   missing:['ru','fr','de','ko'],missingPersonal:['fr','de','it','pt','nl'],
                   personalReady:true,personal:true,profileMs:8000,engine:true,pack:null,error:'',
                   deviceBusy:false,installing:false,voice:{stage:'idle'},endpointIssue:''};
                const extras = [
                    {code:'fr',name:'法语',native:'Français',personal:true},
                    {code:'de',name:'德语',native:'Deutsch',personal:true},
                    {code:'ja',name:'日语',native:'日本語',system:true,installed:false},
                    {code:'ko',name:'韩语',native:'한국어',system:true,installed:false},
                    {code:'su',name:'巽他语',native:'Basa Sunda',output:false},
                ].filter(row=>!catalogIndex.has(row.code));
                base.languages=[...catalog,...extras];
                window.previewCatalog=update=>draw({...base,...update});
                window.receive=()=>{};
                window.previewCatalog({});
                $('languageTo').click();
            })();
        "#,
        "qa-catalog-filter-init" => "$('languageFilter').click()",
        "qa-catalog-search-init" => "$('languageSearch').value='francais';renderLanguageList()",
        "qa-catalog-input-init" => "$('languageClose').click();$('languageFrom').click()",
        "qa-catalog-home-init" => "$('languageClose').click();window.previewCatalog({from:'su',to:'ru',missing:[],personalReady:false})",
        "qa-catalog-system-init" => r#"
            window.previewCatalog({pack:{phase:'system',title:'安装日语系统语音',
                message:'请在 Windows「语音」设置中添加日语语音，完成后返回这里重新检测。'}});
        "#,
        _=>""
    };
    if !script.is_empty() {
        let _ = view.evaluate_script(script);
        return;
    }
    if !matches!(
        action,
        "qa-home"
            | "qa-setup"
            | "qa-connected"
            | "qa-status"
            | "qa-missing"
            | "qa-prefs"
            | "qa-catalog-targets"
            | "qa-catalog-personal"
            | "qa-catalog-search"
            | "qa-catalog-inputs"
            | "qa-catalog-home"
            | "qa-catalog-system"
    ) {
        return;
    }
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".local");
    let _ = std::fs::create_dir_all(&folder);
    let prefix = "virtual-";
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
