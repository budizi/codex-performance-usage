"""Windows local probe comparison. Only a synthetic CODEX_HOME is written."""
import os, sys, json, time, uuid, subprocess, sqlite3, datetime, statistics, tempfile
from pathlib import Path

def environment(root, thread):
    env=dict(os.environ,CODEX_HOME=str(root))
    if os.getenv("CPU_QA_PID"):
        pid=int(os.environ["CPU_QA_PID"])
        logs=root/'Codex'/'Logs'
        logs.mkdir(parents=True,exist_ok=True)
        stamp=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='milliseconds').replace('+00:00','Z')
        (logs/f'codex-desktop-test-{pid}-t0-qa.log').write_text(
            f"{stamp} INFO rendererWindowAppearance=primary rendererWindowFocused=true rendererWindowId=1\n"
            f"{stamp} INFO IAB_LIFECYCLE received browser sidebar owner sync ownerRoutePath=/local/{thread} windowId=1\n",
            encoding='utf8')
        env["LOCALAPPDATA"]=str(root)
    return env

def fixture(root, thread, turns, limits=False):
    path = root / 'sessions' / 'bench.jsonl'
    path.parent.mkdir()
    now = datetime.datetime.now(datetime.timezone.utc)
    stamp = now.isoformat(timespec='milliseconds').replace('+00:00','Z')
    with path.open('w',encoding='utf8',newline='\n') as out:
        def event(kind, **payload):
            out.write(json.dumps(dict(timestamp=stamp,type=kind,payload=payload),separators=(',',':'))+'\n')
        event('session_meta',id=thread)
        reset=int(now.timestamp())+6*86400
        def usage(n):
            return dict(input_tokens=37000*n,cached_input_tokens=32000*n,output_tokens=4600*n,
                        reasoning_output_tokens=1200*n,total_tokens=41600*n)
        for n in range(1,turns+1):
            t = f'turn-{n}'
            event('event_msg',type='task_started',turn_id=t,model_context_window=96000)
            event('turn_context',turn_id=t,model='gpt-6.3-astra',effort='high')
            event('response_item',type='message',role='user',content=[dict(type='input_text',text='hello world '*32)])
            event('response_item',type='message',role='user',content=[dict(type='input_image',image_url='data:image/png;base64,'+'A'*65536)])
            event('event_msg',type='item_completed',item=dict(type='AgentMessage'),started_at_ms=n*20000,completed_at_ms=n*20000+5200,content_token_count=296)
            event('token_usage_record',turn_id=t,thread_id=thread,response_id=f'r-{n}',model='gpt-6.3-astra',usage=usage(1),thread_token_usage=usage(n))
            extra={}
            if limits:
                extra['rate_limits']=dict(limit_id='codex',plan_type='test',primary=dict(
                    window_minutes=10080,used_percent=n//128,resets_at=reset))
            event('event_msg',type='token_count',info=dict(total_token_usage=usage(n),last_token_usage=usage(1),model_context_window=96000),**extra)
            event('event_msg',type='task_complete',turn_id=t,duration_ms=18000,time_to_first_token_ms=1800)
    with sqlite3.connect(root/'state_5.sqlite') as db:
        db.execute("create table threads(id text primary key,rollout_path text)")
        db.execute("insert into threads values(?,?)",(thread,str(path)))
    db.close()
    return path.stat().st_size

def run(exe,root,n,thread):
    import ctypes as c
    class Counters(c.Structure):
        _fields_=[('size',c.c_ulong),('faults',c.c_ulong),('peak',c.c_size_t),('rest',c.c_size_t*8)]
    dest=root/(uuid.uuid4().hex+'.json')
    start=time.perf_counter()
    p=subprocess.Popen([exe,'--probe',str(dest)],env=environment(root,thread),creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        rc=p.wait(timeout=60)
        dt=(time.perf_counter()-start)*1000
        counters=Counters()
        counters.size=c.sizeof(counters)
        assert c.windll.psapi.GetProcessMemoryInfo(c.c_void_p(int(p._handle)),c.byref(counters),counters.size)
    finally:
        if p.poll() is None:p.kill()
    if rc or not dest.exists():raise RuntimeError(f'probe failed {rc}, keep the local chat selected')
    data=json.loads(dest.read_text(encoding='utf-8-sig'))
    expected={'total':41600*n,'used':41600,'Window':96000,'steps':n,'turns':n}
    for k,v in expected.items():
        assert data[k]==v,(k,v,data[k])
    if 'fast_total' in data:
        assert data['fast_total']==expected['total'] and data['fast_used']==41600 and data['cache']==32000*n and data['complete']
    return dict(elapsed_ms=round(dt,2),peak_ws_mib=round(counters.peak/2**20,2),fast_us=data.get('fast_us'),full_us=data.get('full_us'),slot=data.get('slot'))

if __name__=='__main__':
    # The active thread ID only joins a synthetic index to the real desktop route.
    thread=str(uuid.UUID(os.environ['CODEX_THREAD_ID']))
    for n in [16,4096]:
        with tempfile.TemporaryDirectory() as tmp:
            size=fixture(Path(tmp),thread,n)
            print(n,size,flush=True)
            for i in range(5):
                for exe in sys.argv[1:]:
                    print(Path(exe).parent.name+'/'+Path(exe).name,i,run(exe,Path(tmp),n,thread),flush=True)
