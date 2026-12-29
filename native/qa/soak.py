"""Use --benchmark on synthetic data, with the existing local desktop route selected."""
from compare import fixture,environment
from pathlib import Path
import os,sys,time,tempfile,subprocess,json,uuid,datetime

thread=str(uuid.UUID(os.environ['CODEX_THREAD_ID']))
quota_only='--quota-only' in sys.argv
limits=quota_only or '--limits' in sys.argv
for mode in (['quota'] if quota_only else ['static','append']):
    with tempfile.TemporaryDirectory() as tmp:
        home=Path(tmp)
        size=fixture(home,thread,4096,limits)
        reset=int(time.time())+6*86400
        dest=home/'result.json'
        exe=Path(sys.argv[1]).resolve()
        with subprocess.Popen([exe,'--benchmark',dest],env=environment(home,thread),
                              creationflags=subprocess.CREATE_NO_WINDOW) as p:
            try:
                if mode!='static':
                    time.sleep(2)
                    with (home/'sessions'/'bench.jsonl').open('a',encoding='utf8',newline='\n') as f:
                        for i in range(120):
                            if p.poll() is not None:break
                            stamp=datetime.datetime.now(datetime.timezone.utc).isoformat().replace('+00:00','Z')
                            row=dict(timestamp=stamp,type='token_usage_record',
                                     payload=dict(thread_id=thread,turn_id='active',response_id='app-'+str(i),
                                                  model='gpt-6.3-astra' if limits else 'test',usage=dict(input_tokens=100,cached_input_tokens=25,output_tokens=20,total_tokens=120)))
                            if not quota_only:
                                f.write(json.dumps(row,separators=(',',':'))+'\n')
                            if limits:
                                limit=dict(window_minutes=10080,used_percent=32,resets_at=reset)
                                quota=dict(type='token_count',rate_limits=dict(limit_id='codex',plan_type='test',primary=limit))
                                if quota_only:
                                    # A change in the details must not repaint identical bar labels.
                                    quota['rate_limits']['secondary']=dict(window_minutes=300,used_percent=i/2,
                                                                           resets_at=reset-6*86400+14400)
                                f.write(json.dumps(dict(timestamp=stamp,type='event_msg',payload=quota),separators=(',',':'))+'\n')
                            f.flush()
                            time.sleep(.25)
                assert p.wait(55)==0
            finally:
                if p.poll() is None:p.kill()
        report=json.loads(dest.read_text(encoding='utf8'))
        print(mode,size,report,flush=True)
        assert report['details']==3
        if limits and 'estimate_at_us' in report:assert report['estimate_at_us']
        if mode=='static':assert report['updates']==0
        else:assert report['updates']>=50
        if quota_only:assert report['bar_redraws']==0, 'keep the host size unchanged during this check'
