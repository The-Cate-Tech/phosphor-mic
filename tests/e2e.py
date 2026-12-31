#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
"""End-to-end checks of phosphor-mic against a real PipeWire + WirePlumber.

    python3 tests/e2e.py /path/to/phosphor-mic        audio only
    python3 tests/e2e.py /path/to/phosphor-mic gui    also opens the window (needs a display)

Runs its own PipeWire, WirePlumber and D-Bus in /tmp/e2e-run with its own home
in /tmp/e2e-home, so it never touches the sound or settings of the session it
is started from. Needs pipewire, wireplumber, pw-cat, pw-loopback, dbus-daemon,
numpy, and xdotool for the recording part of the window test. Meant for a clean
container or VM. Q=128,256 picks the buffer sizes to try; below 256, gaps are only
meaningful where the audio threads get realtime priority (they do on a desktop).
"""
import os, signal, subprocess as sp, sys, time, struct, shutil, glob, json, re
import numpy as np
BIN = sys.argv[1]; GUI = len(sys.argv) > 2 and sys.argv[2] == 'gui'
RT='/tmp/e2e-run'; HOME='/tmp/e2e-home'
for d in (RT,HOME): shutil.rmtree(d, ignore_errors=True); os.makedirs(d, mode=0o700)
E=dict(os.environ, XDG_RUNTIME_DIR=RT, HOME=HOME, DBUS_SESSION_BUS_ADDRESS=f'unix:path={RT}/bus', G_MESSAGES_DEBUG='')
for k in ('XDG_CONFIG_HOME','XDG_DATA_HOME','XDG_CACHE_HOME'): E.pop(k,None)
REC=f'{HOME}/Music/Phosphor Mic'
res=[]
def ok(name, cond, info=''):
    res.append(bool(cond)); print(('PASS ' if cond else 'FAIL ')+name+(f'  [{info}]' if info!='' else ''), flush=True)
def bg(cmd, log=None, **k):
    f=open(log,'wb') if log else sp.DEVNULL
    return sp.Popen(cmd, env=E, stdout=f, stderr=sp.STDOUT, **k)
def sh(*cmd, t=20):
    return sp.run(cmd, env=E, capture_output=True, text=True, timeout=t)
def wav(p):
    b=open(p,'rb').read(); i=b.index(b'data'); n=struct.unpack('<I',b[i+4:i+8])[0]
    return np.frombuffer(b[i+8:i+8+n],'<f4'), len(b)-i-8
SR=48000
rng=np.random.default_rng(1)
def tone(sec):
    n=rng.standard_normal(int(sec*SR)); n=np.convolve(n,np.hanning(24)/12,'same'); return (.25*n/np.abs(n).max()*1.5).astype('<f4')
def save(p,x):
    d=x.astype('<f4').tobytes()
    open(p,'wb').write(b'RIFF'+struct.pack('<I',50+len(d))+b'WAVEfmt '+struct.pack('<IHHIIHH',16,3,1,SR,SR*4,4,32)+b'data'+struct.pack('<I',len(d))+d)
save(f'{HOME}/tone.wav', tone(120)); save(f'{HOME}/short.wav', tone(3))
os.makedirs(f'{HOME}/.config/wireplumber/bluetooth.lua.d'); os.makedirs(f'{HOME}/.config/wireplumber/wireplumber.conf.d')
open(f'{HOME}/.config/wireplumber/bluetooth.lua.d/80-off.lua','w').write('bluez_monitor.enabled = false\nbluez_midi_monitor = bluez_midi_monitor or {}\nbluez_midi_monitor.enabled = false\n')
open(f'{HOME}/.config/wireplumber/wireplumber.conf.d/80-off.conf','w').write('wireplumber.profiles = { main = { hardware.bluetooth = disabled\n hardware.video-capture = disabled\n support.logind = disabled } }\n')
bus=bg(['dbus-daemon','--session',f'--address=unix:path={RT}/bus','--nofork','--nopidfile']); time.sleep(.5)
def start_pw():
    a=bg(['pipewire'],f'{HOME}/pw.log'); time.sleep(1); b=bg(['wireplumber'],f'{HOME}/wp.log'); time.sleep(2.5); return a,b
def start_mic():
    p=bg(['pw-loopback','-m','[ MONO ]','--capture-props=media.class=Audio/Sink node.name=fakein audio.position=[MONO]','--playback-props=media.class=Audio/Source node.name=fakemic node.description="Fake Mic" audio.position=[MONO] priority.session=1500']); time.sleep(1); return p
def play(f='tone.wav'): p=bg(['pw-cat','-p','--target','fakein',f'{HOME}/{f}']); time.sleep(.6); return p
def stop(p,s=signal.SIGTERM,t=10):
    if p.poll() is None:
        p.send_signal(s)
        try: p.wait(t)
        except sp.TimeoutExpired: p.kill(); p.wait(); return 'hung'
    return p.returncode
def capture(sec, target='phosphor_mic'):
    out=f'{HOME}/cap.wav'
    if os.path.exists(out): os.remove(out)
    p=bg(['pw-cat','-r','--target',target,'--format','f32','--rate','48000','--channels','1',out],f'{HOME}/cap.log')
    # Without the target PipeWire quietly records another mic: check the link.
    time.sleep(.8); linked=any(l.startswith(target+':') for l in sh('pw-link','-l').stdout.splitlines())
    time.sleep(sec-.8); stop(p,signal.SIGINT)
    if not linked: print(f'  {target} is not there'); return np.zeros(0)
    try: return wav(out)[0]
    except (OSError,ValueError): print('  no capture:', open(f'{HOME}/cap.log').read()[-200:]); return np.zeros(0)
def gaps(x):
    """runs of >=32 exact zeros inside sound; returns (count, longest ms)"""
    nz=np.flatnonzero(np.abs(x)>1e-7)
    if len(nz)<2: return (-1,0)
    d=np.diff(nz); g=d[d>32]; return len(g), (g.max()/48 if len(g) else 0)
def rms(x): return 20*np.log10(max(1e-9,float(np.sqrt(np.mean(np.square(x)))))) if len(x) else -180
pw,wp=start_pw(); mic=start_mic()
print('versions:', sh('pipewire','--version').stdout.split('\n')[1].strip(), '|', sh(BIN,'--version').stdout.strip())
# 1 CLI
ok('cli: --help', sh(BIN,'--help').returncode==0)
ok('cli: unknown option refused', sh(BIN,'--headles').returncode!=0)
# Tune to my room, on files: a quiet room, then "words" (bursts with a dying tail)
t=np.arange(SR*10)/SR%0.9; words=(np.where(t<0.35,1.0,0.6*10**(-3*(t-0.35)/0.6))*rng.standard_normal(SR*10)*0.1).astype('<f4')
save(f'{HOME}/quiet.wav',(rng.standard_normal(SR*3)*3e-4).astype('<f4')); save(f'{HOME}/words.wav',words+(rng.standard_normal(SR*10)*3e-4).astype('<f4'))
r=sh(BIN,'--measure',f'{HOME}/quiet.wav',f'{HOME}/words.wav'); m=re.search(r't60: Some\(\s*([\d.]+)',r.stdout)
ok('tune to my room measures a 0.6 s room from speech', r.returncode==0 and m and 0.4<float(m.group(1))<0.85 and 'Room:' in r.stdout, m.group(1) if m else r.stderr[-200:])
# 2 processing + recording, Ctrl+C
pl=play()
h=bg([BIN,'--headless','--preset','sm7b','--record'],f'{HOME}/h.log'); time.sleep(4)
x=capture(6); g=gaps(x[SR//2:])
ok('virtual mic carries the sound', rms(x[SR:])>-45, f'{rms(x[SR:]):.1f} dBFS')
ok('virtual mic without gaps', g[0]==0, f'{g[0]} gaps, longest {g[1]:.1f} ms, {len(x)/SR:.1f} s')
t0=open(f'/proc/{h.pid}/stat').read().split(); time.sleep(4); t1=open(f'/proc/{h.pid}/stat').read().split()
cpu=((int(t1[13])+int(t1[14]))-(int(t0[13])+int(t0[14])))/os.sysconf('SC_CLK_TCK')/4*100
ok('cpu use with AI on', cpu<60, f'{cpu:.0f}% of one core')
f=sorted(glob.glob(REC+'/*raw.wav')); a,b=(wav(f[0]) if f else (np.zeros(0),0))
ok('recording readable while still running', len(a)>SR*8, f'{len(a)/SR:.1f} s in header')
rc=stop(h,signal.SIGINT)
ok('Ctrl+C ends cleanly', rc==0, rc)
r,b=wav(f[0]); p,_=wav(f[0].replace('raw','processed'))
ok('recording complete after Ctrl+C', len(r)==len(p) and len(r)*4==b and len(r)>SR*12, f'{len(r)/SR:.1f} s')
gr=gaps(r[SR//2:]); ok('raw recording without gaps', gr[0]==0, f'{gr[0]} gaps, longest {gr[1]:.1f} ms')
# raw/processed alignment on Clean preset
h=bg([BIN,'--headless','--preset','clean','--record','--seconds','4'],f'{HOME}/h2.log'); h.wait(15)
f2=sorted(set(glob.glob(REC+'/*raw.wav'))-set(f)); r,_=wav(f2[0]); p,_=wav(f2[0].replace('raw','processed'))
s=slice(2*SR,2*SR+4800); lags=range(-100,101); c=[float(np.dot(r[s],p[s.start+l:s.stop+l])) for l in lags]
ok('raw and processed takes line up', abs(lags[int(np.argmax(c))])<=2, f'{lags[int(np.argmax(c))]} samples')
# and with every stage on (noise removal and room echo each add their own delay)
h=bg([BIN,'--headless','--preset','shotgun','--record','--seconds','4'],f'{HOME}/h2b.log'); h.wait(15)
f3=sorted(set(glob.glob(REC+'/*raw.wav'))-set(f)-set(f2)); r,_=wav(f3[0]); p,_=wav(f3[0].replace('raw','processed'))
c=[float(np.dot(r[s],p[s.start+l:s.stop+l])) for l in lags]
ok('they still line up with every stage on', abs(lags[int(np.argmax(c))])<=2, f'{lags[int(np.argmax(c))]} samples')
stop(pl)
# 3 the user makes Phosphor Mic the system default: no loop, real mic still used
h=bg([BIN,'--headless','--preset','clean'],f'{HOME}/h3.log'); time.sleep(3)
sh('pw-metadata','0','default.configured.audio.source','{"name":"phosphor_mic"}','Spa:String:JSON'); time.sleep(1.5)
pl=play(); x=capture(3)
ok('works as the system default mic', rms(x[SR:])>-45, f'{rms(x[SR:]):.1f} dBFS')
stop(pl); time.sleep(.5); x=capture(2); ok('no feedback loop as default', rms(x[SR:])<-60, f'{rms(x[SR:]):.1f} dBFS in silence')
sh('pw-metadata','-d','0','default.configured.audio.source')
# 4 unplug / replug
stop(mic); time.sleep(1.5); ok('survives unplugging the mic', h.poll() is None)
mic=start_mic(); time.sleep(1); pl=play(); x=capture(3); ok('sound returns after replugging', rms(x[SR:])>-45, f'{rms(x[SR:]):.1f} dBFS'); stop(pl)
# 5 PipeWire restart
stop(mic); stop(wp); stop(pw); time.sleep(2)
ok('survives PipeWire stopping', h.poll() is None)
pw,wp=start_pw(); mic=start_mic(); time.sleep(1.5); pl=play(); x=capture(3)
ok('virtual mic returns after a PipeWire restart', rms(x[SR:])>-45, f'{rms(x[SR:]):.1f} dBFS')
rc=stop(h,signal.SIGTERM); ok('SIGTERM ends cleanly', rc==0, rc)
# 6 chosen mic target, quantum changes
for q in ([int(v) for v in os.environ['Q'].split(',')] if 'Q' in os.environ else (256,1024,2048,8192)):
    sh('pw-metadata','-n','settings','0','clock.force-quantum',str(q)); stop(pl); time.sleep(.5); pl=play()
    h=bg([BIN,'--headless','--preset','dynamic','--input','fakemic'],f'{HOME}/hq.log'); time.sleep(3); x=capture(4.5); g=gaps(x[SR:]); 
    ok(f'buffer size {q}', rms(x[SR:])>-45 and g[0]==0, f'{rms(x[SR:]):.1f} dBFS, {g[0]} gaps, longest {g[1]:.1f} ms, {len(x)/SR:.1f} s'); (g[0]!=0) and print(sh('pw-link','-l').stdout, open(f'{HOME}/hq.log').read()[-300:]); stop(h,signal.SIGINT)
sh('pw-metadata','-n','settings','0','clock.force-quantum','0'); stop(pl); pl=play()
# 7 started before PipeWire
stop(pl); stop(mic); stop(wp); stop(pw); time.sleep(1)
h=bg([BIN,'--headless','--preset','clean'],f'{HOME}/h7.log'); time.sleep(3); ok('waits when PipeWire is not running', h.poll() is None)
ok('Ctrl+C works while waiting', stop(h,signal.SIGINT)==0)
pw,wp=start_pw(); mic=start_mic()
# 8 GUI
if GUI:
    pl=play(); n0=len(glob.glob(REC+'/*'))
    g=bg([BIN],f'{HOME}/gui.log'); time.sleep(7); ok('window opens', g.poll() is None)
    x=capture(3); ok('window: virtual mic works', rms(x[SR:])>-45, f'{rms(x[SR:]):.1f} dBFS')
    if shutil.which('xdotool') and E.get('DISPLAY'):
        sh('xdotool','key','ctrl+r'); time.sleep(3)
    rc=stop(g); ok('window closes cleanly on logout (SIGTERM)', rc==0, rc)
    new=glob.glob(REC+'/*'); 
    if shutil.which('xdotool') and E.get('DISPLAY'): ok('running take saved on logout', len(new)==n0+2, f'{len(new)-n0} files')
    log=open(f'{HOME}/gui.log').read(); bad=[l for l in log.splitlines() if re.search('CRITICAL|WARNING|panick',l) and 'accessibility bus' not in l]
    ok('no GTK warnings', not bad, ' / '.join(bad[:4])); stop(pl)
for p in (mic,wp,pw,bus): stop(p)
print(f'{sum(res)}/{len(res)} passed'); sys.exit(0 if all(res) else 1)
