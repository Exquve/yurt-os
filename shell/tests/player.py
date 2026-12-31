#!/usr/bin/env python3
# A pretend music player for tests.sh: player.py PICTURE-URL SONG-URL [small]. Needs python3-dbus and python3-gi.
import dbus,dbus.service,dbus.mainloop.glib,sys
from gi.repository import GLib
dbus.mainloop.glib.DBusGMainLoop(set_as_default=True); b=dbus.SessionBus(); n=dbus.service.BusName('org.mpris.MediaPlayer2.test',b)
I='org.mpris.MediaPlayer2.Player'; ART=sys.argv[1]; URL=sys.argv[2]; FULL=len(sys.argv)<4
class P(dbus.service.Object):
    st='Playing'; t='Gece Yolculuğu'; sh=False; lo='None'; pos=80000000
    @dbus.service.method('org.freedesktop.DBus.Properties',in_signature='s',out_signature='a{sv}')
    def GetAll(s,i):
        d={'PlaybackStatus':s.st,'Position':dbus.Int64(s.pos),'Metadata':dbus.Dictionary({'mpris:trackid':dbus.ObjectPath('/t/1'),'mpris:artUrl':ART,'xesam:url':URL,'xesam:title':s.t,'xesam:artist':dbus.Array(['Örnek Sanatçı'],signature='s'),'mpris:length':dbus.Int64(214000000)},signature='sv')}
        d.update({'Shuffle':s.sh,'LoopStatus':s.lo,'CanGoPrevious':True,'CanGoNext':True,'CanSeek':True} if FULL else {'CanGoPrevious':False,'CanSeek':False}); return d
    @dbus.service.signal('org.freedesktop.DBus.Properties',signature='sa{sv}as')
    def PropertiesChanged(s,i,c,v): pass
    @dbus.service.method('org.freedesktop.DBus.Properties',in_signature='ssv')
    def Set(s,i,k,v):
        print('SET',k,v,flush=True)
        if k=='Shuffle': s.sh=bool(v)
        else: s.lo=str(v)
        s.PropertiesChanged(I,{k:v},[])
    @dbus.service.method(I)
    def PlayPause(s): print('CALL PlayPause',flush=True); s.st='Paused' if s.st=='Playing' else 'Playing'; s.PropertiesChanged(I,{'PlaybackStatus':s.st},[])
    @dbus.service.method(I)
    def Next(s): print('CALL Next',flush=True); s.t='İkinci Şarkı'; s.PropertiesChanged(I,{'x':1},[])
    @dbus.service.method(I)
    def Previous(s): print('CALL Previous',flush=True); s.t='Gece Yolculuğu'; s.PropertiesChanged(I,{'x':1},[])
    @dbus.service.method(I,in_signature='ox')
    def SetPosition(s,o,x): print('CALL SetPosition',o,x,flush=True); s.pos=int(x)
P(b,'/org/mpris/MediaPlayer2'); GLib.MainLoop().run()
