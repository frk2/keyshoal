"""Lets a Node test drive GTK apps: one JSON request per line on stdin, one
JSON reply per line on stdout. Used by tests/gtk/chrome_smoke.mjs.

    {"op": "start", "name": "run", "env": {...}}  -> {"display", "runtime", "folder"}
    {"op": "call", "name": "run", "fn": "add_login", "args": [...]}
    {"op": "app", "name": "run", "fn": "click", "args": [...]}
    {"op": "close", "name": "run"}

Replies are {"ok": true, "result": ...} or {"ok": false, "error": "..."}.
"""

import json
import sys
import traceback
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import driver as d  # noqa: E402

# Flows the Node test may call, as driver.<name>(app, *args).
FLOWS = {'create_vault', 'add_login', 'edit_login', 'lock', 'unlock', 'setup_code', 'join', 'set_paused',
         'sync_status', 'wait_status', 'row_titles', 'wait_login', 'keep_version', 'password_history',
         'set_identity', 'identity'}
# App methods it may call.
METHODS = {'click', 'type', 'menu', 'select_row', 'wait_error', 'screenshot', 'gone'}


def main():
    apps = {}
    out = sys.stdout
    sys.stdout = sys.stderr  # Keep stray prints off the reply channel.
    try:
        for line in sys.stdin:
            request = json.loads(line)
            try:
                result = handle(apps, request)
                reply = {'ok': True, 'result': result}
            except Exception as error:  # noqa: BLE001
                traceback.print_exc()
                reply = {'ok': False, 'error': str(error)}
                name = request.get('name')
                if name in apps:
                    reply['screen'] = apps[name].dump()
            out.write(json.dumps(reply) + '\n')
            out.flush()
    finally:
        for app in apps.values():
            app.close()


def handle(apps, request):
    op, name = request['op'], request.get('name')
    args = request.get('args', [])
    if op == 'start':
        app = d.App(name, env=request.get('env'))
        apps[name] = app
        return {'display': app.display, 'runtime': str(app.runtime), 'folder': str(app.folder)}
    app = apps[name]
    if op == 'call':
        if request['fn'] not in FLOWS:
            raise ValueError('unknown flow')
        result = getattr(d, request['fn'])(app, *args)
        # Never send the recovery key back.
        return None if request['fn'] == 'create_vault' else result
    if op == 'app':
        if request['fn'] not in METHODS:
            raise ValueError('unknown method')
        getattr(app, request['fn'])(*args)
        return None
    if op == 'find':
        app.find(*args)
        return True
    if op == 'close':
        apps.pop(name).close()
        return None
    raise ValueError('unknown op')


if __name__ == '__main__':
    main()
