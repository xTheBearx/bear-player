//! A single source for shortcut dispatch, menu labels and offline Help.

use super::super::{Dialog as D, Menu as M};
use super::*;
use Action::*;
use preferences::Page::Main as Settings;

pub(super) const CTRL: u8 = 1;
pub(super) const SHIFT: u8 = 2;
pub(super) const ALT: u8 = 4;
const BOTH: u8 = CTRL | SHIFT;

macro_rules! catalog {
    ($( $m:expr,$k:ident,$t:literal,$name:literal,$a:expr; )*) => {
        pub(in crate::desktop) const SHORTCUTS: &[(&str,&str)] = &[
            $(($t,$name)),*
        ];
        pub(super) const BINDINGS:&[(u8,K,Action)]=&[
            $(($m,K::$k,$a)),*
        ];
    };
}

catalog! {
    CTRL,O,"Ctrl+O","Open files",Dialog(D::Open);
    CTRL,D,"Ctrl+D","Open a folder",Dialog(D::Folder);
    BOTH,O,"Ctrl+Shift+O","Add files",Dialog(D::Add);
    CTRL,S,"Ctrl+S","Save playlist",Dialog(D::Save);
    CTRL,N,"Ctrl+N","Open network address",Menu(M::Network);
    CTRL,V,"Ctrl+V","Paste network address",PasteAddress;
    CTRL,Q,"Ctrl+Q","Quit",Quit;
    CTRL,Comma,"Ctrl+,","Preferences",Menu(M::Preferences(Settings));
    CTRL,Z,"Ctrl+Z","Undo queue edit",Revision(false);
    CTRL,Y,"Ctrl+Y","Redo queue edit",Revision(true);
    CTRL,F,"Ctrl+F","Filter queue",Menu(M::Search);
    CTRL,A,"Ctrl+A","Select all visible rows",SelectAll;
    CTRL,T,"Ctrl+T","New queue",Tab(None);
    CTRL,W,"Ctrl+W","Close queue",CloseCurrent;
    BOTH,T,"Ctrl+Shift+T","Reopen queue",ReopenTab;
    CTRL,Tab,"Ctrl+Tab","Next queue",Navigate(true);
    ALT,Left,"Alt+Left","Previous queue",Navigate(false);
    ALT,Right,"Alt+Right","Next queue",Navigate(true);
    CTRL,B,"Ctrl+B","Bookmark position",Menu(M::Bookmark);
    CTRL,L,"Ctrl+L","Playlists and bookmarks",Menu(M::Library);
    CTRL,R,"Ctrl+R","Reload file",Reload;
    CTRL,I,"Ctrl+I","File details",Details;
    CTRL,J,"Ctrl+J","File details",Details;
    CTRL,K,"Ctrl+K","Search commands",Menu(M::Commands);
    CTRL,Num1,"Ctrl+1","Split view",View(Layout::Split);
    CTRL,Num2,"Ctrl+2","Cinema view",View(Layout::Cinema);
    CTRL,Num3,"Ctrl+3","Compact view",View(Layout::Compact);
    0,Num1,"1","Split view",View(Layout::Split);
    0,Num2,"2","Cinema view",View(Layout::Cinema);
    0,Num3,"3","Compact view",View(Layout::Compact);
    CTRL,Num0,"Ctrl+0","Fit image",PhotoZoom(K::Num0);
    CTRL,Equals,"Ctrl++","Zoom in",PhotoZoom(K::Equals);
    CTRL,Minus,"Ctrl+-","Zoom out",PhotoZoom(K::Minus);
    BOTH,Num1,"Ctrl+Shift+1","Actual pixels",Pixels;
    0,F1,"F1","How to use Bear Player",Menu(M::Guide);
    0,F3,"F3","Playback statistics",Key(K::F3);
    0,F4,"F4","Find caption text",Menu(M::Find);
    0,F5,"F5","Earlier caption cue",Key(K::F5);
    0,F6,"F6","Later caption cue",Key(K::F6);
    0,F7,"F7","Compare media",Key(K::F7);
    0,F8,"F8","Save frame",Key(K::F8);
    0,F9,"F9","Save contact sheet",Key(K::F9);
    0,F10,"F10","Decoder inspector",Key(K::F10);
    0,F,"F","Full screen",Key(K::F);
    0,F11,"F11","Full screen",Key(K::F);
    0,Y,"Y","Picture in picture",Key(K::Y);
    0,U,"U","Always on top",Key(K::U);
    0,Q,"Q","Show or hide queue",ToggleQueue;
    0,Delete,"Delete","Remove selected files",Remove;
    0,Space,"Space","Play or pause",Key(K::Space);
    0,S,"S","Stop",Key(K::S);
    0,N,"N","Next file",Key(K::N);
    0,P,"P","Previous file",Key(K::P);
    0,X,"X","Shuffle",Key(K::X);
    0,R,"R","Repeat",Key(K::R);
    0,L,"L","Repeat",Key(K::R);
    0,I,"I","Image duration",Key(K::I);
    0,Period,".","Next frame",Key(K::Period);
    0,E,"E","Next frame",Key(K::Period);
    0,Comma,",","Previous frame",Key(K::Comma);
    SHIFT,E,"Shift+E","Previous frame",Key(K::Comma);
    0,LeftBracket,"[","Start loop",Key(K::LeftBracket);
    0,RightBracket,"]","End loop",Key(K::RightBracket);
    0,Backslash,"\\","Clear loop",Key(K::Backslash);
    0,Left,"Left","Back five seconds",Skip(-5);
    0,Right,"Right","Forward five seconds",Skip(5);
    SHIFT,Left,"Shift+Left","Back three seconds",Skip(-3);
    SHIFT,Right,"Shift+Right","Forward three seconds",Skip(3);
    CTRL,Left,"Ctrl+Left","Back one minute",Skip(-60);
    CTRL,Right,"Ctrl+Right","Forward one minute",Skip(60);
    BOTH,Left,"Ctrl+Shift+Left","Back five minutes",Skip(-300);
    BOTH,Right,"Ctrl+Shift+Right","Forward five minutes",Skip(300);
    0,Up,"Up","Raise volume",Key(K::Up);
    0,Down,"Down","Lower volume",Key(K::Down);
    0,M,"M","Mute",Key(K::M);
    0,Minus,"-","Slower",Key(K::Minus);
    0,Equals,"=","Faster",Key(K::Equals);
    0,A,"A","Audio menu",Menu(M::Audio);
    0,B,"B","Next audio track",CycleAudio;
    0,Z,"Z","Crossfade",Key(K::Z);
    CTRL,E,"Ctrl+E","Equalizer and effects",Menu(M::Sound);
    0,V,"V","Video menu",Menu(M::Video);
    0,D,"D","Deinterlace",Key(K::D);
    0,T,"T","Captions menu",Menu(M::Subtitles);
    0,C,"C","Toggle captions",Key(K::C);
    0,G,"G","Earlier captions",Key(K::G);
    0,H,"H","Later captions",Key(K::H);
    0,J,"J","Chapters",Menu(M::Chapters);
    0,PageUp,"Page Up","Previous chapter",Key(K::PageUp);
    0,PageDown,"Page Down","Next chapter",Key(K::PageDown);
    SHIFT,P,"Shift+P","Previous chapter",Key(K::PageUp);
    SHIFT,N,"Shift+N","Next chapter",Key(K::PageDown);
    SHIFT,S,"Shift+S","Save frame",Key(K::F8);
    SHIFT,V,"Shift+V","Toggle captions",Key(K::C);
}

pub(super) fn modifiers(held: Mod) -> u8 {
    let ctrl = held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
    let shift = held.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    let alt = held.intersects(Mod::LALTMOD | Mod::RALTMOD);
    let base = (u8::from(ctrl) * CTRL) | (u8::from(shift) * SHIFT);
    base | (u8::from(alt) * ALT)
}

pub(super) fn lookup(k: K, held: Mod) -> Option<Action> {
    let mut flags = modifiers(held);
    let key = match k {
        K::Plus | K::Equals | K::KpPlus => {
            flags &= !SHIFT;
            K::Equals
        }
        K::KpMinus => K::Minus,
        K::Kp0 => K::Num0,
        K::Kp1 => K::Num1,
        _ => k,
    };
    BINDINGS
        .iter()
        .find(|&&(m, v, _)| m == flags && v == key)
        .map(|v| v.2)
}

pub(in crate::desktop) fn same(a: Action, b: Action) -> bool {
    match (a, b) {
        (Key(x), Key(y)) | (PhotoZoom(x), PhotoZoom(y)) => x == y,
        (Menu(x), Menu(y)) => x == y,
        (View(x), View(y)) => x == y,
        (Dialog(x), Dialog(y)) => x == y,
        (Revision(x), Revision(y)) | (Navigate(x), Navigate(y)) => x == y,
        (Skip(x), Skip(y)) => x == y,
        (Tab(x), Tab(y)) => x == y,
        _ => std::mem::discriminant(&a) == std::mem::discriminant(&b),
    }
}

#[test]
fn default_keys_are_unique_and_match_the_help_table() {
    let mut seen = std::collections::HashSet::new();
    assert_eq!(SHORTCUTS.len(), BINDINGS.len());
    for &(flags, key, want) in BINDINGS {
        assert!(seen.insert((flags, key)));
        let mut mods = Mod::NOMOD;
        for (bit, m) in [
            (CTRL, Mod::LCTRLMOD),
            (SHIFT, Mod::RSHIFTMOD),
            (ALT, Mod::LALTMOD),
        ] {
            if flags & bit != 0 {
                mods |= m;
            }
        }
        assert!(same(lookup(key, mods).unwrap(), want));
    }
}
