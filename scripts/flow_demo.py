"""Gera fita sintética e compara o replay Rust com somas independentes. Sem rede."""
from pathlib import Path
import json
import random
import subprocess
import sys

BASE = Path(__file__).resolve().parents[1]
OUT = BASE / 'data' / 'fluxo'
APP = BASE / 'target' / 'debug' / ('wt_flow.exe' if sys.platform=='win32' else 'wt_flow')
START = 1796994000000
SIDES = ('buy','sell','unknown')

def generate(symbol, tick, start_price):
    rng = random.Random(1212)
    stream = dict(symbol=symbol,source='simulator',session='teste-01')
    header = dict(stream=stream, rules=dict(tick_micros=tick, max_age_ms=5000,
                dominance_pct=60, min_coverage_pct=90, min_move_ticks=2))
    data, tape = [header], []
    price = start_price
    for second in range(721):
        phase = max(0, (second-1)//60)
        slope = [0,1,-1,0,1,1,1,0,-1,-1,0,1][phase]
        bias = [0,1,-1,0,1,1,1,1,1,-1,0,1][phase]
        if second and second%5 == 0:
            price += tick*slope
        # Três negócios distintos no mesmo milissegundo, nunca inferir lado do preço.
        for j,side in enumerate(SIDES):
            qty = [10+5*bias,10-5*bias,1][j]
            if phase==10:
                side='unknown'
            seq = len(tape)+1
            ts = START + second*1000
            event = dict(stream=stream, seq=seq, trade_id=str(seq), time_ms=ts,
                         received_ms=ts, price_micros=price+tick*(rng.choice([-1,0,1]) if j!=2 else 0),
                         quantity=qty, aggressor=side)
            tape.append(event)
            data.append(event)
            if seq%150==0:
                data.append(event)
        if second%5==0:
            data.append(dict(as_of_ms=ts))
    data.append(dict(as_of_ms=ts+6000))
    return data,tape

def encode(data):
    return ''.join(json.dumps(d,separators=(',',':'))+'\n' for d in data).encode()

def volumes(tape):
    result = dict.fromkeys(SIDES,0)
    for t in tape:
        result[t['aggressor']] += t['quantity']
    return result

def delta(v):
    return v['buy']-v['sell'] if v['buy']+v['sell'] else None

def check(frames,tape,tick):
    assert len(frames)==146
    for f in frames:
        end=f['as_of_ms']
        included=[e for e in tape if e['time_ms']<=end]
        assert len(included)==f['accepted'] and f['duplicates']==len(included)//150
        assert volumes(included)==f['accumulated']
        assert f['cumulative_delta']==delta(volumes(included))
        for w in f['windows']:
            start=end-w['duration_ms']
            active=[e for e in included if e['time_ms']>start]
            v=volumes(active)
            assert v==w['volume'] and delta(v)==w['delta']
            levels={}
            for e in active:
                row=levels.setdefault(str(e['price_micros']),dict.fromkeys(SIDES,0))
                row[e['aggressor']]+=e['quantity']
            assert levels==w['by_price']
            if w['move_ticks'] is not None:
                base=[e for e in included if e['time_ms']<=start][-1]
                assert w['move_ticks']==(active[-1]['price_micros']-base['price_micros'])//tick
            if w['previous_delta'] is not None:
                prev=[e for e in included if start-w['duration_ms']<e['time_ms']<=start]
                assert w['previous_delta']==delta(volumes(prev))
    assert [f['windows'][1]['reading'] for f in frames[72::12]]==[
        'Up','Up','BuyStalled','BuyAgainstDrop','Down','LowCoverage','Up']
    assert all(w['reading']=='Stale' for w in frames[-1]['windows'])

def main():
    if not __debug__:
        raise RuntimeError('Execute sem -O para ativar as conferências.')
    OUT.mkdir(exist_ok=True, parents=True)
    view={}
    for symbol,tick,price in [('WIN',5000000,130000000000),('WDO',500000,5400000000)]:
        data,tape=generate(symbol,tick,price)
        raw=encode(data)
        result=subprocess.run([APP],input=raw,stdout=subprocess.PIPE,check=True).stdout
        assert result==subprocess.run([APP],input=raw,stdout=subprocess.PIPE,check=True).stdout
        frames=[json.loads(line) for line in result.splitlines()]
        check(frames,tape,tick)
        for broken in [data[:-2],data[:2]+data[3:],data[:2]+[dict(data[1],quantity=999)]+data[2:],
                       data[:1]+[dict(time_ms=START,volume=0)],data+[data[-1]]]:
            err=subprocess.run([APP],input=encode(broken),capture_output=True)
            assert err.returncode!=0 and b'interrompido' in err.stderr
        (OUT/f'{symbol}.jsonl').write_bytes(raw)
        (OUT/f'{symbol}-quadros.jsonl').write_bytes(result)
        print(symbol,len(tape),'negocios,',frames[-1]['duplicates'],'duplicatas,',len(frames),'quadros OK')
        # Embutir somente os campos necessários. O navegador não classifica o fluxo.
        view[symbol]=[dict(s=(f['as_of_ms']-START)//1000,p=f['last_price_micros']/1e6,
             d=f['cumulative_delta'],n=f['accepted'],dup=f['duplicates'],tick=tick/1e6,
             w=[dict(r=w['reading'],m=w['move_ticks'],v=w['volume'],d=w['delta'],a=w['previous_delta']) for w in f['windows']]) for f in frames]
    page=(BASE/'scripts/flow_view.html').read_text(encoding='utf8')
    (OUT/'Replay-WR.html').write_text(page.replace('/*FRAMES*/null',json.dumps(view,separators=(',',':'))),encoding='utf8')

if __name__=='__main__':
    main()
