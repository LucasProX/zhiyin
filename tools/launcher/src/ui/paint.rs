use super::*;
use crate::bundle::EXPANDED;
use gp::{GpGraphics, RectF};
const INK: u32 = 0x172035;
const SUB: u32 = 0x52607c;
const BLUE: u32 = 0x1669e4;

unsafe fn pill(g: *mut GpGraphics, area: [f32; 4], r: f32, c1: u32, c2: u32) {
    let [x, y, width, height] = area;
    let mut path = null_mut();
    let d = 2. * r.min(width / 2.).min(height / 2.);
    gp::GdipCreatePath(gp::FillModeAlternate, &mut path);
    for (a, b, start) in [
        (x, y, 180.),
        (x + width - d, y, 270.),
        (x + width - d, y + height - d, 0.),
        (x, y + height - d, 90.),
    ] {
        gp::GdipAddPathArc(path, a, b, d, d, start, 90.);
    }
    gp::GdipClosePathFigure(path);
    let brush = if c1 == c2 {
        let mut b = null_mut();
        gp::GdipCreateSolidFill(c1, &mut b);
        b.cast()
    } else {
        let mut b = null_mut();
        let rect = RectF {
            X: x,
            Y: y,
            Width: width,
            Height: height,
        };
        gp::GdipCreateLineBrushFromRect(
            &rect,
            c1,
            c2,
            gp::LinearGradientModeForwardDiagonal,
            gp::WrapModeTileFlipXY,
            &mut b,
        );
        b.cast()
    };
    gp::GdipFillPath(g, brush, path);
    gp::GdipDeleteBrush(brush);
    gp::GdipDeletePath(path);
}
struct Text {
    dc: HDC,
    scale: f32,
    zh: bool,
}
impl Text {
    unsafe fn line(
        &self,
        text: &str,
        rect: [i32; 4],
        size: i32,
        weight: i32,
        rgb: u32,
        align: u32,
    ) {
        let [x, y, w, h] = rect;
        let px = |v: i32| (v as f32 * self.scale).round() as i32;
        let mut r = RECT {
            left: px(x),
            top: px(y),
            right: px(x + w),
            bottom: px(y + h),
        };
        let value = text.encode_utf16().collect::<Vec<_>>();
        let font = CreateFontW(
            -px(size),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as _,
            0,
            0,
            CLEARTYPE_QUALITY as _,
            0,
            if self.zh && !text.is_ascii() {
                w!("Microsoft YaHei UI")
            } else {
                w!("Segoe UI")
            },
        );
        let old = SelectObject(self.dc, font);
        SetTextColor(self.dc, (rgb & 0xff00) | ((rgb & 0xff) << 16) | (rgb >> 16));
        DrawTextW(
            self.dc,
            value.as_ptr(),
            value.len() as i32,
            &mut r,
            align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(self.dc, old);
        DeleteObject(font);
    }
    unsafe fn center(&self, value: &str, y: i32, h: i32, size: i32, weight: i32, color: u32) {
        self.line(value, [8, y, WIDTH - 16, h], size, weight, color, DT_CENTER);
    }
}

fn error_copy(issue: Issue, zh: bool) -> (String, String, String) {
    let (title, detail, hint) = match (issue, zh) {
        (Issue::MissingWeb, true) => (
            "还需要 WebView2",
            "知音用它显示主界面。请安装微软官方运行库。",
            "下载后运行安装程序，再点「重新检测」。",
        ),
        (Issue::MissingWeb, false) => (
            "WebView2 is missing",
            "The app needs Microsoft’s WebView2 Runtime.",
            "Run the downloaded installer, then choose Check again.",
        ),
        (Issue::MissingVc, true) => (
            "还需要 Visual C++ 运行库",
            "语音引擎需要微软的 Visual C++ x64 运行库。",
            "下载后运行安装程序，再点「重新检测」。",
        ),
        (Issue::MissingVc, false) => (
            "Visual C++ is missing",
            "The speech engine needs Microsoft Visual C++ x64.",
            "Run the downloaded installer, then choose Check again.",
        ),
        (Issue::Damaged, true) => (
            "文件不完整",
            "程序或模型没有通过完整性检查。",
            "请从 GitHub 重新下载完整的 zhiyin.exe。",
        ),
        (Issue::Damaged, false) => (
            "Incomplete download",
            "An application or voice file failed verification.",
            "Download a fresh copy of zhiyin.exe from GitHub.",
        ),
        (Issue::Disk, true) => (
            "可用空间不足",
            "请在当前用户的本地应用目录所在磁盘上",
            "腾出至少 1.1 GB 空间，再重试。",
        ),
        (Issue::Disk, false) => (
            "Not enough free space",
            "Free at least 1.1 GB on the drive containing",
            "your local app data, then try again.",
        ),
        (Issue::Busy, true) => (
            "文件正在使用中",
            "请等另一个知音窗口完成准备。",
            "如果知音已经打开，正常退出后再试。",
        ),
        (Issue::Busy, false) => (
            "Files are in use",
            "Wait for the other copy to finish preparing.",
            "If zhiyin is open, quit it and try again.",
        ),
        (Issue::Cache, true) => (
            "无法准备本地文件",
            "请检查本地应用目录是否可写。",
            "你的设置和保存的样音不会被清除。",
        ),
        (Issue::Cache, false) => (
            "Cannot prepare files",
            "Check write access to your local app data folder.",
            "Your preferences and voice sample are kept separately.",
        ),
        (Issue::Timeout, true) => (
            "打开知音用时较长",
            "请查看任务栏是否已有知音窗口或错误提示。",
            "如果仍未打开，请退出知音后重试。",
        ),
        (Issue::Timeout, false) => (
            "Still waiting for zhiyin",
            "Check the taskbar for another window or message.",
            "If needed, quit the app and try again.",
        ),
        (Issue::Io(5), true) => (
            "无法写入程序文件",
            "请确认当前账户可以写入本地应用目录。",
            "使用自己的 Windows 账户重新打开知音。",
        ),
        (Issue::Io(5), false) => (
            "Access denied",
            "Your account needs write access to local app data.",
            "Run zhiyin from your own Windows account.",
        ),
        (Issue::Io(code) | Issue::Launch(code), true) => {
            return (
                "知音没有成功打开".into(),
                format!("Windows 返回代码 0x{:08X}", code as u32),
                "请重试，仍无法打开时请将此代码反馈给我们。".into(),
            )
        }
        (Issue::Io(code) | Issue::Launch(code), false) => {
            return (
                "Could not open zhiyin".into(),
                format!("Windows code 0x{:08X}", code as u32),
                "Please retry or share this code with the developer.".into(),
            )
        }
        (Issue::Canceled, _) => ("", "", ""),
    };
    (title.into(), detail.into(), hint.into())
}

unsafe fn draw(dc: HDC, scale: f32, v: View) {
    let zh = v.zh;
    let t = |cn: &'static str, en: &'static str| if zh { cn } else { en };
    let mut g = null_mut();
    gp::GdipCreateFromHDC(dc, &mut g);
    gp::GdipSetPageUnit(g, gp::UnitPixel);
    gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias8x8);
    gp::GdipScaleWorldTransform(g, scale, scale, gp::MatrixOrderAppend);
    gp::GdipGraphicsClear(g, 0xfff7f9fe);
    pill(g, [-3., -3., 438., 320.], 1., 0xffeff8ff, 0xfff6f3ff);
    let active = |b| v.hover == Some(b) || v.focus == Some(b);
    let error = matches!(v.phase, Phase::Failed(_));
    let seconds = if v.animated && !error {
        v.started.elapsed().as_secs_f32()
    } else {
        0.
    };
    let close = if active(Button::Close) {
        0xffd6ddea
    } else {
        0x99dde4ef
    };
    pill(g, [392., 11., 27., 27.], 14., close, close);
    // A small, animated version of the desktop waveform icon.
    let cy = if error { 67. } else { 81. };
    for (dy, spread, alpha) in [(9., 3., 0x08), (6., 2., 0x0e), (3., 1., 0x12)] {
        let color = (alpha << 24) | 0x3979ed;
        pill(
            g,
            [
                179. - spread,
                cy - 37. + dy - spread,
                74. + 2. * spread,
                74. + 2. * spread,
            ],
            22.,
            color,
            color,
        );
    }
    pill(g, [179., cy - 37., 74., 74.], 20., 0xff24c0fa, 0xff7759fa);
    for (i, len) in [12., 27., 43., 23., 35., 16.].iter().enumerate() {
        let movement = if seconds > 0. {
            (seconds * 5.6 + i as f32 * 1.15).sin() * 0.19
        } else {
            0.
        };
        let h = len * (1. + movement);
        let x = 191. + i as f32 * 9.;
        pill(g, [x, cy - h / 2., 5.5, h], 2.75, 0xffffffff, 0xffffffff);
    }
    if error {
        for (button, x, w) in [(Button::Retry, 32., 162.), (Button::Download, 206., 194.)] {
            if button == Button::Download && !v.has_download() {
                continue;
            }
            let (x, w) = if v.has_download() {
                (x, w)
            } else {
                (81., 270.)
            };
            let (a, b) = if v.has_download() && button == Button::Retry {
                if active(button) {
                    (0xffd9e5ff, 0xffd9e5ff)
                } else {
                    (0xffe6edfc, 0xffe6edfc)
                }
            } else if active(button) {
                (0xff0870dc, 0xff335cee)
            } else {
                (0xff178cf9, 0xff3769ff)
            };
            pill(g, [x, 242., w, 46.], 13., a, b);
        }
    } else {
        pill(g, [35., 218., 362., 7.], 3.5, 0xffdbe2f2, 0xffdbe2f2);
        if let Phase::Run(Stage::Extracting(n)) = v.phase {
            let w = (n as f32 / EXPANDED as f32 * 362.).clamp(7., 362.);
            pill(g, [35., 218., w, 7.], 3.5, 0xff18acf6, 0xff5161fa);
        } else if matches!(v.phase, Phase::Run(Stage::Opening) | Phase::Finished) {
            pill(g, [35., 218., 362., 7.], 3.5, 0xff18acf6, 0xff5161fa);
        } else {
            let x = 35. + 128. * (1. - (seconds * 3.8).cos());
            pill(g, [x, 218., 106., 7.], 3.5, 0xff18acf6, 0xff5161fa);
        }
    }
    gp::GdipDeleteGraphics(g);
    SetBkMode(dc, TRANSPARENT as i32);
    let text = Text { dc, scale, zh };
    text.line("×", [392, 9, 27, 28], 19, 400, SUB, DT_CENTER);
    text.line("zhiyin", [20, 11, 104, 26], 16, 700, 0x465371, DT_LEFT);
    if let Phase::Failed(issue) = v.phase {
        let (title, line1, line2) = error_copy(issue, zh);
        text.center(&title, 119, 38, 22, 700, INK);
        text.center(&line1, 163, 24, 14, 400, SUB);
        text.center(&line2, 188, 24, 14, 400, SUB);
        if v.has_download() {
            let bad = issue == Issue::Damaged;
            text.line(
                if bad {
                    t("重试", "Retry")
                } else {
                    t("重新检测", "Check again")
                },
                [32, 242, 162, 46],
                15,
                600,
                BLUE,
                DT_CENTER,
            );
            text.line(
                if bad {
                    t("重新下载", "Download again")
                } else {
                    t("从微软下载", "Microsoft download")
                },
                [206, 242, 194, 46],
                15,
                600,
                0xffffff,
                DT_CENTER,
            );
        } else {
            text.center(t("重试", "Retry"), 242, 46, 15, 600, 0xffffff);
        }
    } else {
        let (title, sub) = match v.phase {
            Phase::Run(Stage::Checking) => (
                t("正在检查运行环境", "Checking your PC"),
                t(
                    "确认本地程序和语音组件可用",
                    "Checking app files and speech components",
                ),
            ),
            Phase::Run(Stage::Waiting) => (
                t("知音正在准备中", "Already preparing"),
                t(
                    "另一个窗口正在准备文件，完成后自动打开",
                    "Waiting for the other copy to finish",
                ),
            ),
            Phase::Run(Stage::Extracting(_)) => (
                t("正在准备知音", "Preparing zhiyin"),
                t(
                    "首次打开，正在展开并校验离线语音模型",
                    "Unpacking and verifying speech models",
                ),
            ),
            _ => (
                t("正在打开知音", "Opening zhiyin"),
                t("本地语音组件已就绪", "Local speech components are ready"),
            ),
        };
        text.center(title, 137, 34, 23, 700, INK);
        text.center(sub, 176, 24, 14, 400, SUB);
        if let Phase::Run(Stage::Extracting(n)) = v.phase {
            let amount = format!("{} / {} MB", n / 1_000_000, EXPANDED / 1_000_000);
            text.line(&amount, [35, 233, 220, 23], 13, 400, SUB, DT_LEFT);
            text.line(
                &format!("{}%", n * 100 / EXPANDED),
                [298, 233, 99, 23],
                14,
                600,
                BLUE,
                DT_RIGHT,
            );
            text.center(
                t(
                    "下次双击即可直接打开",
                    "Next time, just double-click to launch.",
                ),
                265,
                23,
                13,
                400,
                0x61708b,
            );
        } else {
            text.center(
                t(
                    "各说各的话，听懂彼此。",
                    "Speak your language. Play together.",
                ),
                248,
                25,
                14,
                400,
                SUB,
            );
        }
    }
}

pub(super) unsafe fn frame(dc: HDC, w: i32, h: i32, v: View) {
    let buffer = CreateCompatibleDC(dc);
    let bitmap = CreateCompatibleBitmap(dc, w, h);
    if !buffer.is_null() && !bitmap.is_null() {
        let old = SelectObject(buffer, bitmap);
        draw(buffer, w as f32 / WIDTH as f32, v);
        BitBlt(dc, 0, 0, w, h, buffer, 0, 0, SRCCOPY);
        SelectObject(buffer, old);
    }
    DeleteObject(bitmap);
    DeleteDC(buffer);
}
