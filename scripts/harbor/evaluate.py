"""Forward chat requests over the runner's pipes. The runner has no outbound network."""
import json
import os
import secrets
import signal
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer


class Relay(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        size = int(self.headers.get('Content-Length', '0'))
        if (self.path != '/v1/chat/completions' or not 0 < size <= 1048576 or
                self.headers.get('Authorization') != 'Bearer ' + os.environ['TL_EVALUATION']):
            self.send_error(400)
            return
        request = json.loads(self.rfile.read(size))
        print(json.dumps(request, ensure_ascii=False), flush=True)
        reply = sys.stdin.buffer.readline(1048577)
        if not reply or len(reply) > 1048576:
            self.send_error(502)
            return
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)


if __name__ == '__main__':
    os.environ['TL_EVALUATION'] = secrets.token_urlsafe(32)
    with HTTPServer(('127.0.0.1', 0), Relay) as relay:
        threading.Thread(target=relay.serve_forever, daemon=True).start()
        cmd = ['harbor', 'run', *sys.argv[1:], '--base-url',
               f'http://127.0.0.1:{relay.server_port}/v1', '--api-key-name', 'TL_EVALUATION',
               '--agent-kwarg', 'record_terminal_session=false', '--agent-kwarg', 'max_turns=12']
        child = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=sys.stderr)
        signal.signal(signal.SIGINT, lambda *_: child.send_signal(signal.SIGINT))
        signal.signal(signal.SIGTERM, lambda *_: child.send_signal(signal.SIGINT))
        sys.exit(child.wait())
