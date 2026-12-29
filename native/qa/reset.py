"""Packaged EXE acceptance. Synthetic chat data, two owners and independent deadlines."""
from compare import environment
from pathlib import Path
import datetime, json, os, shutil, sqlite3, subprocess, sys, tempfile, time, uuid

def run(exe, root):
    me, peer, other = [str(uuid.uuid4()) for _ in range(3)]
    env = environment(root, me)
    assert env.get("LOCALAPPDATA") == str(root), "Set CPU_QA_PID to the desktop host process ID"
    # The portable copy should sit outside the simulated archive extractor's temp tree.
    scratch=root/"Temp"
    scratch.mkdir(exist_ok=True)
    env.update(TMP=str(scratch),TEMP=str(scratch),TMPDIR=str(scratch))
    now = int(time.time())
    old, new = now + 380000, now + 500000
    sessions = root/"sessions"
    sessions.mkdir()
    def append(chat, offset, kind, **payload):
        stamp = datetime.datetime.fromtimestamp(now+offset,datetime.timezone.utc).isoformat().replace("+00:00","Z")
        row = dict(timestamp=stamp,type=kind,payload=payload)
        with (sessions/(chat+".jsonl")).open("a",encoding="utf8") as out:
            print(json.dumps(row,separators=(",",":")),file=out)
    with sqlite3.connect(root/"state_5.sqlite") as db:
        db.execute("CREATE TABLE threads (id TEXT PRIMARY KEY, rollout_path TEXT, updated_at INTEGER, creator_account_id TEXT)")
        for chat in me,peer,other:
            append(chat,-550,"session_meta",id=chat)
            db.execute("INSERT INTO threads VALUES (?,?,?,?)",
                       (chat,str(sessions/(chat+".jsonl")),now,"A" if chat!=other else "B"))
    db.close()
    def call(chat, offset, seq, reset, used, amount, duplicate=False):
        record=dict(thread_id=chat,model="gpt-6.3-astra",turn_id="t",response_id=str(seq),
                    usage=dict(input_tokens=1000*amount,cached_input_tokens=0,output_tokens=0))
        append(chat,offset,"token_usage_record",**record)
        if duplicate:
            append(chat,offset,"token_usage_record",**record)
        limits=dict(limit_id="codex",plan_type="synthetic",
                    primary=dict(window_minutes=300,resets_at=now+6000,used_percent=7),
                    secondary=dict(window_minutes=10080,resets_at=reset,used_percent=used))
        append(chat,offset,"event_msg",type="token_count",rate_limits=limits)
    def probe():
        dest=root/(uuid.uuid4().hex+".json")
        subprocess.run([exe,"--quota-check",dest],check=True,timeout=30,env=env,
                       creationflags=subprocess.CREATE_NO_WINDOW)
        return json.loads(dest.read_bytes())["quota"]
    # Other owner is newer, but cannot affect any account or chat totals.
    call(other,-1,1,new+10000,99,100)
    for i in range(10):
        call(peer,-500+i*10,i,old,i,10)
    call(me,-300,1,old,9,50)
    call(me,-200,2,new-7,0,1,duplicate=True)
    call(me,-180,3,new,0,2)
    for _ in range(2):
        q=probe()
        assert q["steps"]==2 and abs(q["chat_week_percent"]-0.3)<1e-7,q
        assert q["week"]["used_percent"]==0 and q["five_hours"]["used_percent"]==7,q
    # The current cycle has a different conversion rate. Force a cache miss.
    for i in range(1,7):
        call(peer,-150+i*10,i+20,new,i,20)
    q=probe()
    assert abs(q["chat_week_percent"]-0.15)<1e-7 and q["week"]["used_percent"]==6,q
    call(peer,-40,40,new+30000,0,1)
    q=probe()
    assert q["steps"]==0 and q["chat_week_percent"] is None,q
    print("OK: owner isolation, duplicate, early reset, jitter, 0.30% -> 0.15%, peer reset")

if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp)
        exe=Path(sys.argv[1]).resolve()
        if "--local-cache" in sys.argv:
            portable=root/"Temp"/"7zO123" if "--temporary" in sys.argv else root/"便携 位置"
            portable.mkdir(parents=True)
            exe=Path(shutil.copy2(exe,portable))
            cache=portable/"quota-v2"
            if "--blocked" in sys.argv:
                cache.write_bytes(b"unavailable")
        run(exe,root)
        if "--local-cache" in sys.argv:
            assert not (root/"CodexPerformanceUsage"/"quota-v2").exists()
            if "--temporary" in sys.argv:
                assert not cache.exists()
            elif "--blocked" in sys.argv:
                assert cache.read_bytes()==b"unavailable"
            else:
                assert any(cache.glob("cpu-*.bin"))
            print("OK: executable-relative cache or in-memory fallback")
