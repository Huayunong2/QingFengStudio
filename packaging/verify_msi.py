import ctypes as c, sys, hashlib, tempfile, subprocess
from pathlib import Path
from db936 import dll, check
import msilib as m
p=Path(sys.argv[1]).resolve(strict=True)
root=Path(__file__).resolve().parents[1]
d=Path(tempfile.mkdtemp(dir=root/".tools",prefix="verified-"))
def select(sql,fields):
    v=read.OpenView(sql)
    v.Execute(None)
    result=[]
    while rec:=v.Fetch():
        result.append(tuple(rec.GetString(i+1) for i in range(fields)))
    v.Close()
    return result
read=m.OpenDatabase(str(p),m.MSIDBOPEN_READONLY)
actions=dict(select("SELECT * FROM CustomAction",2))
assert actions=={"LocalLogin":"51","CloseLogin":"19","CloseService":"19"}
seq={a:int(n) for a,cond,n in select("SELECT * FROM InstallExecuteSequence",3)}
assert seq['InstallValidate']<seq['LocalLogin']<seq['CloseLogin']<seq['CloseService']<seq['InstallInitialize']
assert select("SELECT * FROM ServiceInstall",1)==[]
assert select("SELECT * FROM ServiceControl",1)==[]
assert set(select("SELECT * FROM Registry",1))=={("InstalledKey",),("SyncToolKey",)}
assert select("SELECT * FROM Shortcut",1)==[("AppLink",)]
assert select("SELECT * FROM RemoveFile",1)==[("EmptyFolder",)]
assert select("SELECT * FROM Media",4)[0][3]=="#payload.cab"
files={fid:fn.split('|')[-1] for fid,fn in select("SELECT File, FileName FROM File",2)}
assert files=={"QingFengExe":"qingfeng.exe","SyncExe":"qingfeng-sync.exe","WVLoader":"WebView2Loader.dll"},files
assert dict(select("SELECT * FROM Property",2))["ProductName"]=="清风清理"
assert dict(select("SELECT * FROM Property",2))['ProductVersion']=='5.0.1'
assert len(select("SELECT * FROM Upgrade",1))==2
assert 'RemoveExistingProducts' in dict(select("SELECT * FROM InstallExecuteSequence",2))
assert select("SELECT * FROM Environment",1)==[]
assert select("SELECT * FROM IniFile",1)==[]
assert len(select("SELECT * FROM Registry",5))==2
assert {x[2] for x in select("SELECT * FROM Registry",5)}=={r'Software\Huayunong2\QingFeng\Installer'}
assert set(select("SELECT * FROM FeatureComponents",2))=={("Main","Program"),("Main","SyncTool")}
assert dict(select("SELECT File, Component_ FROM File",2))["SyncExe"]=="SyncTool"
assert dict(select("SELECT * FROM Property",2))['ProductCode']=='{AA6C7420-0625-477F-9BFB-22AD397D6853}'
read.Close()
db,view,rec=c.c_uint(),c.c_uint(),c.c_uint()
check(dll.MsiOpenDatabaseW(str(p),None,c.byref(db)))
check(dll.MsiDatabaseOpenViewW(db,"SELECT Data FROM _Streams WHERE Name='payload.cab'",c.byref(view)))
check(dll.MsiViewExecute(view,0))
check(dll.MsiViewFetch(view,c.byref(rec)))
buf=c.create_string_buffer(65536)
cab=d/'check.cab'
with cab.open('xb') as out:
    while True:
        n=c.c_uint(len(buf))
        check(dll.MsiRecordReadStream(rec,1,buf,c.byref(n)))
        if not n.value: break
        out.write(buf.raw[:n.value])
for handle in rec,view,db:
    dll.MsiCloseHandle(handle)
target=d/"extracted"
target.mkdir()
subprocess.run(["expand.exe","-F:*",str(cab),str(target)],check=True,stdout=subprocess.DEVNULL)
assert {item.name.lower() for item in target.iterdir()}=={fid.lower() for fid in files}
for fid,name in files.items():
    data=(target/fid).read_bytes()
    assert data==(root/'.tools'/'target'/'release'/name).read_bytes()
    print(name,len(data),hashlib.sha256(data).hexdigest())
print('Payload verified. MSI SHA256:',hashlib.sha256(p.read_bytes()).hexdigest())
