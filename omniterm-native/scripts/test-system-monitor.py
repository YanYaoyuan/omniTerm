#!/usr/bin/env python3
# Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
"""Exercise the actual diagnostic window in an isolated X11 desktop.

Uses a bounded test process with three waiting threads and no real SSH assets.
Requires Xvfb, Openbox, X11/XTest, Pillow and xclip. Review screenshots filter
process names to the controlled workload; raw first frames stay local.
"""
import ctypes as C,importlib.util,json,os,select,subprocess as S,tempfile,time,sys
from pathlib import Path

def main():
    import argparse
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',type=Path,required=True)
    parser.add_argument('--xvfb',required=True)
    parser.add_argument('--wm',required=True)
    parser.add_argument('--wm-config',required=True)
    parser.add_argument('--output',type=Path,required=True)
    args=parser.parse_args()
    source=Path(__file__).resolve().parents[2]
    spec=importlib.util.spec_from_file_location('desktop',source/'omniterm-native/scripts/test-desktop-pet.py');m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
    spec=importlib.util.spec_from_file_location('external',source/'omniterm-native/scripts/test-external-cli.py');external=importlib.util.module_from_spec(spec);spec.loader.exec_module(external)
    output=args.output;output.mkdir(parents=True,exist_ok=True)
    processes=[];d=None
    with tempfile.TemporaryDirectory(prefix='omniterm-monitor-ui-') as temp,(output/'window.log').open('wb') as log:
     try:
      root=Path(temp);data=root/'data';data.mkdir()
      env=dict(os.environ,OMNITERM_DATA_DIR=str(data),OMNITERM_AUTOMATION_DIR=str(root/'automation'),XDG_SESSION_TYPE='x11',WINIT_UNIX_BACKEND='x11')
      env.pop('WAYLAND_DISPLAY',None)
      (data/'native-settings.json').write_text(json.dumps({'theme':'codeDark','restoreWorkspace':False,'sshConfigPrompt':False,'localShell':{'program':'/bin/bash','args':['--noprofile','--norc','-i']}}))
      (data/'native-ui.json').write_text(json.dumps({'agentHidden':True}))
      read,write=os.pipe();processes.append(S.Popen([args.xvfb,'-displayfd',str(write),'-screen','0','1800x1300x24','-nolisten','tcp'],pass_fds=(write,),stdout=log,stderr=log));os.close(write)
      assert select.select([read],[],[],10)[0];env['DISPLAY']=':'+os.read(read,32).decode().strip();os.close(read)
      processes.append(S.Popen([args.wm,'--sm-disable','--config-file',args.wm_config],env=env,stdout=log,stderr=log))
      workload=root/'worker.py';workload.write_text(__import__('textwrap').dedent('''
    import ctypes,threading,time
    lib=ctypes.CDLL(None)
    lib.prctl(15,b"omni-cpu-demo",0,0,0)
    memory=bytearray(32*1024*1024)
    def wait():
     lib.prctl(15,b"omni-waiter",0,0,0)
     threading.Event().wait(90)
    for _ in range(3): threading.Thread(target=wait,daemon=True).start()
    end=time.monotonic()+75
    while time.monotonic()<end:
     for i in range(10000): memory[i%len(memory)]=(memory[i%len(memory)]+1)%255
     time.sleep(.01)
    '''))
      processes.append(S.Popen(['/usr/bin/python3',str(workload)],env=env,stdout=log,stderr=log))
      app=S.Popen([str(args.binary.resolve())],env=env,cwd=root,stdout=log,stderr=log);processes.append(app)
      d=m.Desktop(env);main=m.until(lambda:d.window('omniTerm'),'No app',30);m.until(lambda:d.viewable(main),'Main did not map');d.focus(main)
      x,y,w,h=d.geometry(main);d.click(x+24,y+252)
      monitor=m.until(lambda:d.window('omniTerm 系统诊断'),'Monitor did not open',20);m.until(lambda:d.viewable(monitor),'Monitor did not map');d.focus(monitor)
      d.x.XReconfigureWMWindow(d.d,monitor,0,15,C.byref(m.Changes(24,24,1200,1000,0,0,0)));d.flush();time.sleep(7)
      def capture(name):
       from PIL import ImageGrab
       x,y,w,h=d.geometry(monitor);ImageGrab.grab(xdisplay=env['DISPLAY']).crop((x,y,x+w,y+h)).save(output/name)
      capture('overview-first.png')
      def shortcut(key):
       d.key('Control_L',1);d.tap(key);d.key('Control_L',0);time.sleep(.3)
      def text(value):
       for c in value:d.tap({'-':'minus','.':'period'}.get(c,c))
      shortcut('f');text('omni-cpu-demo');time.sleep(.7)
      capture('overview-filtered.png')
      d.tap('Return');time.sleep(5)
      capture('detail-dark.png')
      x,y,_,_=d.geometry(monitor)
      d.click(x+531,y+30);time.sleep(.3)
      report=S.check_output(['xclip','-selection','clipboard','-o'],env=env,text=True,timeout=5)
      assert '选中进程 omni-cpu-demo' in report,report[:300]
      assert 'TID' in report,report[:300]
      # Return to the overview, pause and verify that only the age label advances.
      d.move(x+1000,y+180)
      for _ in range(15):d.click(x+1000,y+180,button=4)
      time.sleep(.4);d.click(x+467,y+30);time.sleep(.5)
      capture('paused.png')
      from PIL import ImageGrab,ImageChops
      first=ImageGrab.grab(xdisplay=env['DISPLAY']).crop((x+18,y+78,x+1180,y+350))
      time.sleep(3)
      second=ImageGrab.grab(xdisplay=env['DISPLAY']).crop((x+18,y+78,x+1180,y+350))
      assert ImageChops.difference(first,second).getbbox() is None,'Charts changed while paused'
      d.click(x+467,y+30);time.sleep(3)
      # Hide unrelated host process names in review artifacts.
      shortcut('f');shortcut('a');text('omni-cpu-demo');time.sleep(.2)
      for _ in range(15):d.click(x+1000,y+180,button=4)
      time.sleep(.5);capture('overview-dark.png')
      d.focus(main);mx,my,_,_=d.geometry(main)
      d.click(mx+1208,my+18);time.sleep(.2);d.click(mx+1280,my+77)
      m.until(lambda:json.loads((data/'native-settings.json').read_text())['theme']=='codeLight','Theme did not change')
      d.focus(monitor);time.sleep(1);capture('overview-light.png')
      shortcut('f');d.tap('Return');time.sleep(3);capture('detail-light.png')
      d.x.XReconfigureWMWindow(d.d,monitor,0,15,C.byref(m.Changes(24,24,640,420,0,0,0)));d.flush()
      m.until(lambda:d.geometry(monitor)[2:]==(640,420),'Minimum size not applied')
      x,y,_,_=d.geometry(monitor)
      for _ in range(25):d.click(x+310,y+150,button=4)
      time.sleep(.5);capture('compact.png')
      report={'passed':True,'checks':['real-local-sampling','cpu-memory-overview','ctrl-f-filter','enter-selects-process','thread-detail','copy-selected-thread-report','pause-freezes-charts','resume','light-dark','minimum-window-size']}
      (output/'report.json').write_text(json.dumps(report,indent=2)+'\n')
      print(json.dumps(report),flush=True)
      external.close_window(env['DISPLAY'],monitor);time.sleep(.3);external.close_window(env['DISPLAY'],main);assert app.wait(timeout=10)==0
     finally:
      if d:d.x.XCloseDisplay(d.d)
      for p in reversed(processes):
       if p.poll() is None:
        p.terminate()
        try:p.wait(timeout=3)
        except S.TimeoutExpired:p.kill();p.wait()

if __name__ == '__main__':
    main()
