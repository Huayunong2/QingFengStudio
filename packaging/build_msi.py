"""Build the x64 per-user MSI with CPython 3.12 on Windows, after build.ps1."""
from pathlib import Path
import hashlib
import json
import struct
import tempfile
import tomllib
from db936 import create
import msilib as m
from msilib import schema, sequence

root=Path(__file__).resolve().parents[1]
payload=root/'.tools'/'target'/'release'
work=Path(tempfile.mkdtemp(prefix='build-',dir=root/'.tools'))
version=json.loads((root/'package.json').read_text('utf8'))['version']
assert version == '5.0.1', "Assign a new product code and adjust upgrade limits for each release"
assert version == json.loads((root/'src-tauri/tauri.conf.json').read_text('utf8'))['version']
assert version == tomllib.loads((root/'src-tauri/Cargo.toml').read_text('utf8'))['package']['version']
outfile=work/f'QingFeng-{version}-Full-x64.msi'
files=[
    ('QingFengExe','qingfeng.exe',version+'.0'),
    ('SyncExe','qingfeng-sync.exe',version+'.0'),
    ('WVLoader','WebView2Loader.dll','1.0.3800.47')]
cabfiles=[]
rows=[]
for i,(fileid,filename,file_version) in enumerate(files,1):
    f=payload/filename
    data=f.read_bytes()
    if fileid=='WVLoader' and hashlib.sha256(data).hexdigest().upper()!='86545B66CDB0603BC26B626FB9AD610CB6E71F28D468F5EA66DF23B03DDA96D5':
        raise ValueError("Review the new WebView2 loader version and signature")
    offset=struct.unpack_from('<I',data,60)[0]
    assert data[offset:offset+6]==b'PE\0\0\x64\x86'
    cabfiles.append((str(f),fileid))
    name={'QingFengExe':filename, 'SyncExe':'QFSYNC.EXE|'+filename, 'WVLoader':'WV2LOAD.DLL|'+filename}[fileid]
    rows.append((fileid,'SyncTool' if fileid=='SyncExe' else 'Program',name,len(data),file_version,None,16896,i))
cab=work/'payload.cab'
m.FCICreate(str(cab),cabfiles)
db=create(outfile)
def add(table,*values):
    m.add_data(db,table,values)
for table in schema.tables:
    table.create(db)
add('_Validation',*schema._Validation_records)
si=db.GetSummaryInformation(20)
for key,value in [
        (m.PID_TITLE,'Installation Database'),(m.PID_SUBJECT,'QingFeng 5.0.1 Full x64'),
        (m.PID_AUTHOR,'Huayunong2'),(m.PID_TEMPLATE,'x64;2052'),
        (m.PID_REVNUMBER,m.gen_uuid()),(m.PID_WORDCOUNT,10),
        (m.PID_PAGECOUNT,500),(m.PID_APPNAME,'Windows Installer')]:
    si.SetProperty(key,value)
si.Persist()
del si
add('Property',('ProductName','清风清理'),('ProductLanguage','2052'),('ProductVersion','5.0.1'),
    ('Manufacturer','Huayunong2'),('ProductCode','{AA6C7420-0625-477F-9BFB-22AD397D6853}'),
    ('UpgradeCode','{1434745E-2823-4FC3-9D42-E0A36C366FA0}'),('INSTALLLEVEL','1'),
    ('SecureCustomProperties','QFOLDER;QFNEWER;QFKEEPSHARED'),
    ('ARPNOMODIFY','1'),('ARPPRODUCTICON','Wind.ico'),('DefaultUIFont','Normal'))
add('Icon',('Wind.ico',m.Binary(str(root/'src-tauri'/'icons'/'icon.ico'))))
add('Directory',('TARGETDIR',None,'SourceDir'),('LocalAppDataFolder','TARGETDIR','.'),
    ('ProgramsDir','LocalAppDataFolder','Programs'),('INSTALLDIR','ProgramsDir','QingFeng'),
    ('ProgramMenuFolder','TARGETDIR','.'))
add('Feature',('Main',None,'清风清理',None,1,1,'INSTALLDIR',0))
add('Component',('Program','{9D9E8012-9D22-4D25-8207-118839CB31D2}','INSTALLDIR',260,None,'InstalledKey'))
add('Registry',('InstalledKey',1,r'Software\Huayunong2\QingFeng\Installer','Version','5.0.1','Program'))
add('Component',('SyncTool','{BCF97F34-B12F-435B-8E90-C0B39EA82D7F}','INSTALLDIR',260,None,'SyncToolKey'))
add('Registry',('SyncToolKey',1,r'Software\Huayunong2\QingFeng\Installer','SyncToolVersion','5.0.1','SyncTool'))
add('FeatureComponents',('Main','Program'),('Main','SyncTool'))
add('File',*rows)
add('Shortcut',('AppLink','ProgramMenuFolder','QINGFENG|清风清理','Program','[#QingFengExe]',None,'清风清理',None,None,None,1,'INSTALLDIR'))
add('RemoveFile',('EmptyFolder','Program',None,'INSTALLDIR',2))
add('Media',(1,len(files),None,'#payload.cab',None,None))
m.add_stream(db,'payload.cab',str(cab))
wvkey=r'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
# Detect stopped as well as running services. The installer must not silently
# remove a machine-wide service on behalf of a single account.
add('RegLocator',
    ('SyncService',2,r'SYSTEM\CurrentControlSet\Services\QingFengChangeLog','ImagePath',18),
    ('LoginEntry',1,r'Software\Microsoft\Windows\CurrentVersion\Run','QingFeng',18),
    ('SystemBuild',2,r'SOFTWARE\Microsoft\Windows NT\CurrentVersion','CurrentBuildNumber',18),('WebMachine',2,wvkey,'pv',2),('WebUser',1,wvkey,'pv',2))
add('AppSearch',('QfService','SyncService'),('QfLogin','LoginEntry'),('QFOSBUILD','SystemBuild'),('WEBMACHINE','WebMachine'),('WEBUSER','WebUser'))
add('Upgrade',
    ('{1434745E-2823-4FC3-9D42-E0A36C366FA0}','4.0.0','5.0.1',None,256,None,'QFOLDER'),
    ('{1434745E-2823-4FC3-9D42-E0A36C366FA0}','5.0.1',None,None,258,None,'QFNEWER'))
add('LaunchCondition',('Installed OR NOT QFNEWER','当前账户已安装相同或更新的清风清理，请从开始菜单打开。'),
    ('Installed OR VersionNT64','此安装包需要 64 位 Windows。'),
    ('Installed OR NOT ALLUSERS','此安装包仅支持为当前用户安装，请勿选择为所有用户安装。'),
    ('Installed OR QFOSBUILD','无法读取 Windows 系统版本，请检查系统信息。'),
    ('Installed OR NOT QFOSBUILD OR 10240 <= QFOSBUILD','清风清理需要 Windows 10 或更高版本。'),
    ('Installed OR (WEBMACHINE AND WEBMACHINE <> "0.0.0.0") OR (WEBUSER AND WEBUSER <> "0.0.0.0")',
     '需要 Microsoft Edge WebView2 运行时。请先从微软官网安装，再重新打开此安装包。'))
actions=set('FindRelatedProducts AppSearch LaunchConditions CostInitialize FileCost CostFinalize InstallValidate InstallInitialize ProcessComponents UnpublishFeatures RemoveRegistryValues RemoveShortcuts RemoveFiles RemoveFolders InstallFiles CreateShortcuts WriteRegistryValues RegisterUser RegisterProduct PublishFeatures PublishProduct InstallFinalize'.split())
seq=[(a,b,450 if a=='LaunchConditions' else n) for a,b,n in sequence.InstallExecuteSequence if a in actions]
assert {a for a,_,_ in seq}==actions
# Use MSI text-only actions. No executable is launched during removal.
# REMOVE=ALL can be set as late as InstallValidate. Stop before InstallInitialize.
removing='Installed AND REMOVE~="ALL" AND NOT UPGRADINGPRODUCTCODE'
add('CustomAction',
    ('LocalLogin',51,'QfExpectedLogin','"[INSTALLDIR]qingfeng.exe" --background'),
    ('CloseLogin',19,None,'请在清风的“设置 → 后台更新”中关闭登录自启，从托盘退出清风，再重试卸载。'),
    ('CloseService',19,None,'检测到快速同步服务。请在清风的“设置 → 后台更新”中卸载辅助服务，再从托盘退出并重试。若其他账户仍需使用，请参阅项目说明。'))
add('InstallExecuteSequence', *seq,
    ('LocalLogin',removing,1410),
    ('CloseLogin',removing+' AND QfLogin AND QfLogin ~= QfExpectedLogin',1420),
    ('CloseService',removing+' AND QfService AND NOT (QFKEEPSHARED = "1")',1430),
    ('RemoveExistingProducts','QFOLDER AND NOT Installed',1510))
add('AdminExecuteSequence',*sequence.AdminExecuteSequence)
add('AdminUISequence',('CostInitialize',None,800),('FileCost',None,900),('CostFinalize',None,1000),('ExecuteAction',None,1300))
add('TextStyle',('Normal','Microsoft YaHei UI',9,0x392820,0),
    ('Heading','Microsoft YaHei UI',15,0xA74424,1),('Label','Microsoft YaHei UI',9,0x764A21,1))
def screen(name,heading,lines,primary,cancel=False):
    add('Dialog',(name,50,50,365,207,3,'清风清理  安装向导','Primary','Primary','Cancel' if cancel else 'Primary'))
    def ctl(item,typ,x,y,w,h,text,nxt=None):
        add('Control',(name,item,typ,x,y,w,h,3,None,text,nxt,None))
    ctl('Header','Text',18,13,332,26,r'{\Heading}'+heading)
    ctl('Line','Line',0,44,365,1,None)
    for i,(y,h,text) in enumerate(lines):
        ctl('Info'+str(i),'Text',18,y,330,h,text)
    ctl('Bottom','Line',0,166,365,1,None)
    ctl('Primary','PushButton',199 if cancel else 279,176,68,21,primary,'Cancel' if cancel else 'Primary')
    add('ControlEvent',(name,'Primary','EndDialog','Exit' if name=='Existing' else 'Return','1',1))
    if cancel:
        ctl('Cancel','PushButton',279,176,68,21,'取消','Primary')
        add('ControlEvent',(name,'Cancel','EndDialog','Exit','1',1))
screen('Welcome','安装清风清理',[
    (54,17,r'{\Label}5.0.1 完整版    /    Windows x64    /    仅当前用户'),
    (78,17,'安装位置'),(95,30,'[INSTALLDIR]'),
    (126,33,'关闭窗口后清风会留在系统托盘。登录自启和快速同步按需开启，安装时不会自动启用。')],'安装',True)
screen('Update','升级清风清理',[
    (54,17,r'{\Label}升级到 5.0.1 完整版    /    仅当前用户'),
    (78,17,'将更新以下位置的程序，保留现有用户数据'),(95,30,'[INSTALLDIR]'),
    (126,33,'请先右键托盘图标退出清风。升级保留用户数据、登录自启设置和已安装的共用服务。')],'升级',True)
screen('Existing','清风清理已安装',[(60,36,'在开始菜单中打开清风清理。右键托盘图标可退出。'),(101,40,'卸载前如已启用自启或辅助服务，请在清风设置中关闭自启、卸载辅助服务，再从托盘退出。')],'关闭')
screen('Complete','安装完成',[(60,34,'从开始菜单打开清风清理。关闭窗口后仍在托盘运行，右键托盘图标可以退出。'),(104,35,'如果启用了登录自启或辅助服务，请在卸载清风前先到设置中关闭自启、卸载辅助服务。')],'完成')
add('InstallUISequence',*(item for item in seq if item[2]<=1000),
    ('Welcome','NOT Installed AND NOT REMOVE AND NOT QFOLDER',1200),('Update','NOT Installed AND NOT REMOVE AND QFOLDER',1202),('Existing','Installed AND NOT REMOVE AND NOT REINSTALL',1201),
    ('ExecuteAction',None,1300),('Complete','NOT REMOVE AND NOT REINSTALL',-1))
db.Commit()
db.Close()
print(outfile)
