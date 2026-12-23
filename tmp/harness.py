# 只給暫時分支用：讓 Windows 版也認得 WINREST_FLYOUT，並印出畫面實際拿到的大小。
import re,sys
p='src/main.rs'; s=open(p,encoding='utf-8',newline='').read()
a='ui::apply_saved_settings(cmd_tx.clone());'
assert a in s
s=s.replace(a,a+'''
                {
                    let kind = match std::env::var("WINREST_FLYOUT").as_deref() {
                        Ok("traffic") => Some(flyout::FlyoutKind::Traffic),
                        Ok("volume") => Some(flyout::FlyoutKind::Volume),
                        Ok("display") => Some(flyout::FlyoutKind::Display),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        flyout::show(cx, &flyouts, kind, None, cmd_tx.clone());
                    }
                }''',1)
open(p,'w',encoding='utf-8',newline='').write(s)
p='src/flyout/traffic.rs'; s=open(p,encoding='utf-8',newline='').read()
s,n=re.subn(r'fn render\(&mut self, _?window: &mut Window, cx: &mut Context<Self>\) -> impl IntoElement \{',
 'fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {\n        eprintln!("render viewport={:?} real={:?} wanted={}", window.viewport_size(), window.bounds().size, self.height);',s)
assert n==1
open(p,'w',encoding='utf-8',newline='').write(s)
