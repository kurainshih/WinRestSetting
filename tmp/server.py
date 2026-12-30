# 假的 api.github.com／github.com：只在 GitHub 的測試主機上用，配合 hosts 與測試憑證。
import http.server, ssl, sys, json, hashlib, os, time
root = sys.argv[1]
def mode(): return open(os.path.join(root, 'mode.txt'), encoding='utf-8').read().strip()
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, f, *a):
        with open(os.path.join(root, 'server.log'), 'a', encoding='utf-8') as o: o.write(mode() + ' ' + self.headers.get('Host', '') + ' ' + f % a + '\n')
    def do_GET(self):
        m = mode(); host = self.headers.get('Host')
        ver = '0.20.0' if m == 'wrongversion' else '0.19.0'
        data = open(os.path.join(root, 'new.exe'), 'rb').read()
        if m == 'garbage': data = b'not an exe' * 1000
        name = f'WinRestSetting-v{ver}-windows-x64.exe'
        if host == 'api.github.com' and self.path == '/repos/kurainshih/WinRestSetting/releases/latest':
            if m == 'ratelimit': self.send_response(403); self.send_header('Content-Length', '2'); self.end_headers(); self.wfile.write(b'{}'); return
            body = json.dumps({'tag_name': 'v' + ver, 'assets': [{'name': name, 'size': len(data), 'state': 'uploaded', 'digest': 'sha256:' + hashlib.sha256(data).hexdigest()}]}).encode()
            self.send_response(200); self.send_header('Content-Length', str(len(body))); self.end_headers(); self.wfile.write(body); return
        if host == 'github.com' and self.path == f'/kurainshih/WinRestSetting/releases/download/v{ver}/{name}':
            self.send_response(302); self.send_header('Location', 'https://api.github.com/cdn/file'); self.send_header('Content-Length', '0'); self.end_headers(); return
        if self.path == '/cdn/file':
            if m == 'corrupt': data = data[:5000] + b'X' + data[5001:]
            self.send_response(200); self.send_header('Content-Length', str(len(data))); self.end_headers()
            step = max(1, len(data) // 40)
            for i in range(0, len(data), step):
                if m == 'truncate' and i > len(data) // 2: self.close_connection = True; return
                self.wfile.write(data[i:i + step])
                if m in ('slow', 'cancel'): time.sleep(0.2)
            return
        self.send_response(404); self.send_header('Content-Length', '0'); self.end_headers()
c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); c.load_cert_chain(os.path.join(root, 'cert.pem'), os.path.join(root, 'key.pem'))
s = http.server.ThreadingHTTPServer(('127.0.0.1', 443), H); s.socket = c.wrap_socket(s.socket, server_side=True); s.serve_forever()
