#!/usr/bin/python3
"""A pretend BlueZ for tests: one adapter, a controller that pairs at once, a phone that asks to compare a number,
a keyboard that shows a code and a headset that never answers. Prints what happens. Needs python3-dbus, python3-gi."""
import dbus, dbus.service, dbus.mainloop.glib
from gi.repository import GLib
dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SystemBus(); name = dbus.service.BusName("org.bluez", bus); A = "/org/bluez/hci0"; agent = []
D, AD = "org.bluez.Device1", "org.bluez.Adapter1"
o = {A: {AD: {"Powered": dbus.Boolean(False), "Name": "pc"}}}
found = {"01": ("Wireless Controller", 78), "02": ("Phone", None), "03": ("Keyboard", None), "04": ("Headset <b>x</b>", None)}
def say(*t): print(*t, flush=True)
def variants(d): return dbus.Dictionary(d, signature="sv")
class Root(dbus.service.Object):
    @dbus.service.method("org.freedesktop.DBus.ObjectManager", out_signature="a{oa{sa{sv}}}")
    def GetManagedObjects(self): return {dbus.ObjectPath(p): {i: variants(v) for i, v in d.items()} for p, d in o.items()}
    @dbus.service.signal("org.freedesktop.DBus.ObjectManager", signature="oa{sa{sv}}")
    def InterfacesAdded(self, p, i): pass
class Manager(dbus.service.Object):
    @dbus.service.method("org.bluez.AgentManager1", in_signature="os", sender_keyword="s")
    def RegisterAgent(self, p, kind, s): agent[:] = [s, p]; say("agent", kind)
    @dbus.service.method("org.bluez.AgentManager1", in_signature="o")
    def RequestDefaultAgent(self, p): pass
class Any(dbus.service.Object):
    def __init__(self, p): self.p = p; super().__init__(bus, p)
    def news(self, i, **k): o[self.p][i].update(k); self.PropertiesChanged(i, variants(k), [])
    @dbus.service.signal("org.freedesktop.DBus.Properties", signature="sa{sv}as")
    def PropertiesChanged(self, i, d, x): pass
    @dbus.service.method("org.freedesktop.DBus.Properties", in_signature="ssv")
    def Set(self, i, k, v): say("set", self.p[-2:], k, bool(v)); self.news(i, **{k: v})
class Adapter(Any):
    @dbus.service.method(AD)
    def StartDiscovery(self): say("search"); GLib.timeout_add(300, self.find)
    def find(self):
        for n, (t, _) in found.items():
            p = f"{A}/dev_{n}"
            if p not in o: o[p] = {D: {"Name": t, "Alias": t, "Paired": dbus.Boolean(False), "Connected": dbus.Boolean(False)}}; Device(p); root.InterfacesAdded(p, {D: variants(o[p][D])})
    @dbus.service.method(AD, in_signature="o")
    def RemoveDevice(self, p): say("forget", p[-2:]); o[p][D].update(Paired=dbus.Boolean(False), Connected=dbus.Boolean(False)); self.PropertiesChanged(AD, variants({}), [])
class Device(Any):
    @dbus.service.method(D, async_callbacks=("ok", "no"))
    def Pair(self, ok, no):
        n = self.p[-2:]; say("pair", n); a = dbus.Interface(bus.get_object(*agent, introspect=False), "org.bluez.Agent1"); me = dbus.ObjectPath(self.p)
        def yes(*_): say("paired", n); self.news(D, Paired=dbus.Boolean(True)); ok()
        def bad(*_): say("refused", n); no(dbus.DBusException("x", name="org.bluez.Error.AuthenticationFailed"))
        if n == "01": yes()
        elif n == "02": a.RequestConfirmation(me, dbus.UInt32(4711), reply_handler=yes, error_handler=bad, timeout=60)
        elif n == "03": a.DisplayPasskey(me, dbus.UInt32(123456), dbus.UInt16(0), reply_handler=lambda: GLib.timeout_add(2500, yes), error_handler=bad)
        else: GLib.timeout_add(500, bad)
        # a question about another device must be refused
        a.RequestAuthorization(dbus.ObjectPath(f"{A}/dev_99"), reply_handler=lambda: say("WRONG: a stranger was accepted"), error_handler=lambda e: say("stranger refused"))
    @dbus.service.method(D)
    def Connect(self):
        say("connect", self.p[-2:]); b = found[self.p[-2:]][1]
        if b: o[self.p]["org.bluez.Battery1"] = {"Percentage": dbus.Byte(b)}
        self.news(D, Connected=dbus.Boolean(True))
    @dbus.service.method(D)
    def Disconnect(self): say("disconnect", self.p[-2:]); self.news(D, Connected=dbus.Boolean(False))
root = Root(bus, "/"); Manager(bus, "/org/bluez"); Adapter(A); say("ready"); GLib.MainLoop().run()
