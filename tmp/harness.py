# 只給暫時分支用：WINREST_PAGE=viewer 啟動時直接打開設定視窗的「看圖」頁。
p='src/main.rs'; s=open(p,encoding='utf-8',newline='').read()
a='ui::apply_saved_settings(cmd_tx.clone());'
assert a in s
s=s.replace(a,a+'''
                if std::env::var_os("WINREST_PAGE").is_some() {
                    show_main_window(cx, &main, Some(ui::Tab::Viewer), req_tx.clone(), cmd_tx.clone());
                }''',1)
open(p,'w',encoding='utf-8',newline='').write(s)
