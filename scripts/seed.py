#!/usr/bin/env python3
"""Fill a throwaway local Forgejo with test data. Usage: seed.py http://127.0.0.1:3999"""
import base64, json, sys, urllib.request
B = sys.argv[1] + "/api/v1"
def call(user, method, path, body=None, ok=(200, 201, 202, 204, 205)):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None)
    r.add_header("Authorization", "Basic " + base64.b64encode(f"{user}:testtest1".encode()).decode())
    r.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(r) as f:
            d = f.read(); return json.loads(d) if d else None
    except urllib.error.HTTPError as e:
        print(method, path, e.code, e.read()[:200]); return None
b64 = lambda s: base64.b64encode(s.encode()).decode()
call("janosch", "POST", "/orgs", {"username": "werkstatt", "visibility": "private"})
team = [t for t in call("janosch", "GET", "/orgs/werkstatt/teams") if t["name"] == "Owners"][0]["id"]
for u in ("mika", "ada"): call("janosch", "PUT", f"/teams/{team}/members/{u}")
for name, desc in (("panel", "Kundenpanel in SvelteKit"), ("ofen", "Build-Worker in Rust"), ("status", "Öffentliche Statusseite")):
    call("janosch", "POST", "/orgs/werkstatt/repos", {"name": name, "description": desc, "auto_init": True, "private": True, "default_branch": "master"})
    for u in ("janosch",): call(u, "PUT", f"/repos/werkstatt/{name}/subscription")
R = "/repos/werkstatt/panel"
css = "\n".join(f".row-{i} {{\n  padding: {i}px;\n}}" for i in range(1, 40)) + "\n"
ts = """import { json } from '@sveltejs/kit';

export type Status = 'running' | 'stopped' | 'failed';

export function label(status: Status): string {
  switch (status) {
    case 'running':
      return 'RUNNING';
    case 'stopped':
      return 'STOPPED';
    default:
      return 'FAILED';
  }
}

export async function load(id: number) {
  const res = await fetch(`/api/servers/${id}`);
  return json(await res.json());
}
"""
call("janosch", "POST", R + "/contents/src/status.ts", {"content": b64(ts), "message": "Panel: Add status labels", "branch": "master"})
call("janosch", "POST", R + "/contents/src/rows.css", {"content": b64(css), "message": "Panel: Add row spacing", "branch": "master"})
def pr(user, repo, branch, title, body, files):
    R = f"/repos/werkstatt/{repo}"
    call(user, "POST", R + "/branches", {"new_branch_name": branch, "old_branch_name": "master"})
    for path, content, msg in files:
        cur = call(user, "GET", f"{R}/contents/{path}?ref={branch}") if path in ("src/status.ts", "src/rows.css", "README.md") else None
        call(user, "PUT" if cur else "POST", f"{R}/contents/{path}", {"content": b64(content), "message": msg, "branch": branch, **({"sha": cur["sha"]} if cur else {})})
    p = call(user, "POST", R + "/pulls", {"title": title, "body": body, "head": branch, "base": "master"})
    return R, p["number"], p["head"]["sha"]
new_ts = ts.replace("'RUNNING'", "'Läuft'").replace("'STOPPED'", "'Gestoppt'").replace("'FAILED'", "'Fehlgeschlagen'").replace("  return json(await res.json());", "  if (!res.ok) throw new Error(`Server ${id}: ${res.status}`);\n  return json(await res.json());")
R, n, sha = pr("janosch", "panel", "fix/panel-status-labels", "Panel: Status als Text mit Punkt",
"""Der Status stand in Großbuchstaben in einer Kapsel und sah aus wie ein Button.

## Was sich ändert

- Status ist jetzt Text mit einem Punkt davor
- `label()` liefert normale Schreibweise
- Fehler beim Laden werden geworfen, siehe [Doku](https://example.test/docs)

| Vorher | Nachher |
|---|---|
| RUNNING | Läuft |
| STOPPED | Gestoppt |

```ts
export const dot = { running: 'green', stopped: 'gray' };
```
""", [("src/status.ts", new_ts, "Panel: Use sentence case for status labels"), ("src/rows.css", css.replace("padding: 7px", "padding: 8px").replace("padding: 30px", "padding: 32px"), "Panel: Align row spacing"), ("src/dot.ts", "export const dot = {\n  running: 'green',\n  stopped: 'gray',\n};\n", "Panel: Add status dot")])
call("janosch", "POST", f"{R}/issues/{n}/labels", {"labels": [call("janosch", "POST", R + "/labels", {"name": "design", "color": "#ce6a3b"})["id"]]})
call("mika", "POST", f"{R}/statuses/{sha}", {"context": "ci / build", "state": "success", "description": "In 42 s fertig"})
call("mika", "POST", f"{R}/statuses/{sha}", {"context": "ci / test", "state": "failure", "description": "1 von 214 Tests fehlgeschlagen"})
call("mika", "POST", f"{R}/issues/{n}/comments", {"body": "Sieht gut aus. Auf dem Handy bricht die Zeile bei **Fehlgeschlagen** noch um, oder?"})
call("ada", "POST", f"{R}/pulls/{n}/reviews", {"event": "REQUEST_CHANGES", "body": "Zwei Kleinigkeiten im Diff.", "comments": [{"path": "src/status.ts", "new_position": 8, "body": "Kommt der Text nicht aus den Übersetzungen?"}, {"path": "src/dot.ts", "new_position": 3, "body": "`gray` gibt es bei uns nicht als Token."}]})
for i in range(14):
    call(("mika", "ada", "janosch")[i % 3], "POST", f"{R}/issues/{n}/comments", {"body": f"Runde {i+1}: Abschnitt {i+2} geprüft, der Abstand passt jetzt.\n\nGetestet bei 1440 und 390 px Breite."})
call("mika", "POST", f"{R}/pulls/{n}/reviews", {"event": "APPROVED", "body": "Passt, von mir aus rein damit."})
for repo, br, t in (("ofen", "feat/cache", "Ofen: Build-Cache auf die SSD legen"), ("status", "fix/refresh", "Status: Beim Aktualisieren springt nichts mehr")):
    R2, n2, _ = pr("mika", repo, br, t, "Kurzer Fix, bitte einmal drüberschauen.", [("README.md", f"# {repo}\n\n{t}\n", f"{repo}: Update readme")])
    call("mika", "POST", f"{R2}/pulls/{n2}/requested_reviewers", {"reviewers": ["janosch"]})
R3, n3, _ = pr("janosch", "ofen", "chore/deps", "Ofen: Abhängigkeiten aktualisiert", "Nur Patch-Versionen.", [("deps.txt", "serde 1\n", "Ofen: Bump deps")])
call("ada", "POST", f"{R3}/pulls/{n3}/reviews", {"event": "APPROVED", "body": ""})
call("mika", "POST", f"{R3}/pulls/{n3}/merge", {"Do": "merge"})
i = call("ada", "POST", "/repos/werkstatt/panel/issues", {"title": "Rechnungen laden in Safari doppelt", "body": "Beim Wechsel zwischen Tabs wird die Liste zweimal angefragt.\n\n- [x] Chrome\n- [ ] Safari", "assignees": ["janosch"]})
call("mika", "POST", f"/repos/werkstatt/panel/issues/{i['number']}/comments", {"body": "@janosch kannst du das reproduzieren?"})
call("ada", "POST", "/repos/werkstatt/ofen/issues", {"title": "Worker bleibt nach OOM hängen", "body": "Siehe Log."})
print(len(call("janosch", "GET", "/notifications?all=true")), "notifications")
