import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import {
  Archive, ArrowDownToLine, ArrowDownWideNarrow, ArrowUpRight, Check, ChevronRight,
  CircleAlert, Clock3, Database, FileCheck2, Files, Folder, FolderOpen, Gamepad2,
  HardDrive, History, Info, Layers3, LoaderCircle, LockKeyhole, Monitor, Plus, RefreshCw,
  Play, RotateCcw, ScanLine, Search, Server, Settings2, Shield, ShieldCheck, Star, UserRound, X,
} from 'lucide-react'
import { artwork, date, matches, readOnly, size, source, title, versionName, views,
  type Action,type Conflict,type Game,type Panel,type Reply,type Version,type View } from './library'
import Dialogs from './Dialogs'
import './styles.css'

const navigation: [View,ReactNode][] = [
  ['all',<Layers3/>], ['favorite',<Star/>], ['unprotected',<Shield/>], ['auto',<RefreshCw/>], ['nas',<Server/>], ['history',<History/>],
  ['local',<Monitor/>], ['steam',<Gamepad2/>], ['xbox',<Gamepad2/>], ['other',<UserRound/>], ['manual',<Folder/>],
]
function Brand() {
  return <div className="brand"><svg viewBox="0 0 200 172" aria-hidden="true"><path fill="currentColor" d="M6 16h48l42 73 50-86h47L96 168Zm72 0h38L97 50Z"/></svg>SaveVault</div>
}
function Art({game, hero=false}:{game:Game;hero?:boolean}) {
  const [image,setImage]=useState<string|null>(null)
  useEffect(()=>{
    let stale=false
    void artwork(game.app,hero).then(url=>{if(!stale)setImage(url)})
    return ()=>{stale=true}
  },[game.app,hero])
  return <div className={hero?'hero-art':'thumb'} aria-hidden="true">
    {image?<img src={image} alt="" onError={()=>setImage(null)}/>:<Gamepad2/>}
  </div>
}

function Status({game:g}:{game:Game}) {
  if(g.nas?.status==='conflict')return <span className="status warn">同步冲突</span>
  if(g.nas?.status==='pending')return <span className="status warn">待同步</span>
  if(g.nas?.status==='error')return <span className="status warn">同步异常</span>
  if(!g.info?.count)return <span className="status warn">{g.error?'无法读取':'空目录'}</span>
  const latest=g.versions[0]
  if (!latest) return <span className="status">未备份</span>
  const changed=latest.created<g.info.modified || latest.bytes!==g.info.bytes || latest.count!==g.info.count
  return <span className={'status '+(changed?'warn':'good')}>{changed?'有更新':'已备份'}</span>
}
function App() {
  const [games,setGames]=useState<Game[]>([])
  const [root,setRoot]=useState('')
  const [selected,setSelected]=useState<number|null>(null)
  const [search,setSearch]=useState('')
  const [view,setView]=useState<View>('all')
  const [sort,setSort]=useState<'date'|'name'|'size'>('date')
  const [busy,setBusy]=useState('')
  const [panel,setPanel]=useState<Panel|null>(null)
  const [conflicts,setConflicts]=useState<Conflict[]>([])
  const [notice,setNotice]=useState({text:'',error:false})
  const [ready,setReady]=useState(false)
  const [showError,setShowError]=useState('')
  const lock=useRef(false)
  const list=useRef<HTMLDivElement>(null)
  const searchBox=useRef<HTMLInputElement>(null)
  const detail=useRef<HTMLElement>(null)
  const receive=useCallback((result:Reply,quiet=false)=>{
    if(result.games)setGames(result.games)
    setRoot(result.root)
    if(result.selected!==null){setView('all');setSearch('');setSelected(result.selected)}
    const conflict=result.conflict
    if(conflict){
      setConflicts(old=>[...old.filter(c=>c.id!==conflict.id),conflict])
    }else if(result.message && !quiet){
      setNotice({text:result.message,error:result.failed||/失败|重试/.test(result.message)})
    }
  },[])
  const request=useCallback(async (action:Action,quiet=false)=>{
    if(lock.current)return false
    lock.current=true
    if(!quiet) {setBusy(action.type);setNotice({text:'',error:false});setShowError('')}
    try {
      const result=await invoke<Reply>('perform',{action})
      receive(result,quiet)
      return true
    } catch(e) {
      const text=String(e)
      setNotice({text,error:true}); setShowError(text)
      return false
    } finally {lock.current=false;setBusy('');setReady(true)}
  },[receive])
  useEffect(()=>{
    void request({type:'scan'},true).then(ok=>{if(!ok)void request({type:'list'},true)})
  },[request])
  useEffect(()=>{
    const off=listen<Reply>('vault-update',event=>receive(event.payload))
    off.catch(e=>setNotice({text:'后台通知不可用，请按 F5 刷新版本列表。'+String(e),error:true}))
    return ()=>{void off.then(fn=>fn()).catch(()=>{})}
  },[receive])
  useEffect(()=>{
    if(panel||busy||!conflicts.length)return
    const [conflict,...rest]=conflicts
    const game=games.find(g=>g.id===conflict.id)
    setConflicts(rest)
    if(game?.nas?.status==='conflict'){
      setNotice({text:'',error:false})
      setShowError('')
      setPanel({type:'conflict',game,conflict})
    }
  },[conflicts,games,panel,busy])
  useEffect(()=>{
    if(!notice.text||notice.error||panel)return
    const timer=window.setTimeout(()=>setNotice({text:'',error:false}),4200)
    return ()=>window.clearTimeout(timer)
  },[notice,panel])
  useEffect(()=>{
    const onKey=(e:KeyboardEvent)=>{
      if(panel)return
      if(e.ctrlKey&&e.key.toLowerCase()==='f'){e.preventDefault();searchBox.current?.focus()}
      if(e.key==='F5'){e.preventDefault();void request({type:'scan'})}
    }
    window.addEventListener('keydown',onKey)
    return ()=>window.removeEventListener('keydown',onKey)
  },[panel,request])
  const filtered=games.filter(g=>matches(g,view,search)).sort((a,b)=>{
    if(view==='history')return b.versions[0].created-a.versions[0].created
    if(sort==='name')return title(a).localeCompare(title(b),'zh-CN')
    if(sort==='size')return (b.info?.bytes||0)-(a.info?.bytes||0)
    return Number(b.favorite)-Number(a.favorite)||Number(a.kind==='other')-Number(b.kind==='other')||(b.info?.modified||0)-(a.info?.modified||0)
  })
  const game=filtered.find(g=>g.id===selected)||filtered[0]
  useEffect(()=>{
    detail.current?.scrollTo(0,0)
    list.current?.querySelector('[aria-current="true"]')?.scrollIntoView({block:'nearest'})
  },[game?.id,sort,view])
  const versions=games.flatMap(g=>g.versions)
  const batch=filtered.filter(g=>g.info?.count)
  function open(p:Panel) {setShowError('');setNotice({text:'',error:false});setPanel(p)}
  function navigate(v:View) {setView(v);setSearch('');setSelected(null);list.current?.scrollTo(0,0)}
  function preferences(g:Game, favorite:boolean, automatic:boolean) {void request({type:'prefs',id:g.id,favorite,automatic})}
  function configure(g:Game) {
    const last=games.find(x=>x.nas)?.nas
    open({type:'nas',game:g,folder:g.nas?.folder??last?.folder??''})
  }
  function syncCard(g:Game) {
    const nas=g.nas
    const attention=nas&&['error','pending','conflict'].includes(nas.status)
    return <div className={'nas-card'+(attention?' attention':'')}>
      <span className="server-icon"><Server/></span>
      <div className="nas-copy">
        <b>NAS / 网盘同步 {nas&&<small className={attention?'warn':'good'}>{{ready:'待检查',synced:'目录已同步',pending:'等待重试',error:'同步异常',conflict:'有冲突'}[nas.status]}</small>}</b>
        <p title={nas?.folder}>{nas?.message||'启动前检查进度，退出后备份并同步'}</p>
        {nas?.checked&&<small>上次同步　{date(nas.checked,true)}</small>}
      </div>
      {nas?<div className="actions">
        <button className="small" onClick={()=>request({type:'sync',id:g.id,launch:false})}><RefreshCw/>{nas.status==='conflict'?'选择版本':'立即同步'}</button>
        <button className="bare square" title="NAS / 网盘同步设置" aria-label="NAS / 网盘同步设置" onClick={()=>configure(g)}><Settings2/></button>
      </div>:<button className="small" onClick={()=>configure(g)}>设置同步<ChevronRight/></button>}
    </div>
  }
  function nav([key,icon]:[View,ReactNode]) {
    const count=games.filter(g=>matches(g,key,'')).length
    const attention=key==='nas'&&games.some(g=>g.nas&&['pending','conflict','error'].includes(g.nas.status))
    return <button key={key} className={'nav-item '+(view===key?'active':'')} aria-pressed={view===key} onClick={()=>navigate(key)}>{icon}{views[key]}{attention&&<i className="nav-dot"/>}<small>{count}</small></button>
  }
  function versionRow(g:Game,v:Version) {
    return <article className="version" key={v.id}>
      <div className="version-symbol">{v.kind==='safety'?<ShieldCheck/>:<Archive/>}</div>
      <div className="version-caption">
        <b title={v.note}>{v.note||versionName(v)}</b>
        <small>{date(v.created,true)}　·　{v.count} 个文件　·　{size(v.bytes)}</small>
      </div>
      <div className="actions">
        <button className="bare square" title="打开备份文件夹" aria-label="打开备份文件夹" onClick={()=>request({type:'reveal',version:v.id})}><FolderOpen/></button>
        <button className="bare square" title="校验文件完整性" aria-label="校验文件完整性" onClick={()=>request({type:'verify',id:g.id,version:v.id})}><FileCheck2/></button>
        <button className="bare square" title="导出版本" aria-label="导出版本" onClick={()=>open({type:'export',game:g,version:v})}><ArrowDownToLine/></button>
        {!readOnly(g)&&<button className="small" onClick={()=>open({type:'restore',game:g,version:v})}><RotateCcw/>恢复</button>}
      </div>
    </article>
  }
  return <div className="shell">
    <aside>
      <Brand/>
      <nav><h4>存档管理</h4>{navigation.slice(0,6).map(nav)}<h4>存档来源</h4>{navigation.slice(6).map(nav)}</nav>
      <div className="sidebar-bottom">
        <button className="vault-info" onClick={()=>open({type:'about'})}><Database/><span>本地备份库<small>{versions.length} 个版本 · {size(versions.reduce((n,v)=>n+v.bytes,0))}</small></span><ChevronRight/></button>
        <button className="add" onClick={()=>open({type:'add'})}><Plus/>添加游戏</button>
      </div>
    </aside>
    <section className="catalog">
      <header><h2>{views[view]}</h2><span className="counter">{filtered.length}</span>
        <button className="bare square" disabled={!!busy||!ready} onClick={()=>request({type:'scan'})} aria-label="重新扫描" title="重新扫描 (F5)">{busy==='scan'||!ready?<RefreshCw className="spin"/>:<ScanLine/>}</button>
      </header>
      <div className="tools"><div className="search"><Search/><input aria-label="搜索游戏" ref={searchBox} value={search} onChange={e=>setSearch(e.target.value)} placeholder="搜索游戏或路径"/>{search?<button className="bare square" onClick={()=>setSearch('')} aria-label="清空搜索"><X/></button>:<kbd>Ctrl F</kbd>}</div>
        {view!=='history'&&<label className="sort" title="排序方式"><ArrowDownWideNarrow/><select aria-label="排序方式" value={sort} onChange={e=>setSort(e.target.value as typeof sort)}><option value="date">收藏、当前用户、最近修改</option><option value="name">游戏名称</option><option value="size">存档大小</option></select></label>}
      </div>
      {(search||view!=='all')&&<div className="filters"><small>已显示 {filtered.length} / {games.length} 个目录</small><button className="link" onClick={()=>navigate('all')}>显示全部</button></div>}
      <div className="entries" ref={list}>{filtered.map(g=><button className="entry" key={g.id} aria-current={game?.id===g.id} title={g.path} onClick={()=>setSelected(g.id)}>
        <Art game={g}/><span className="entry-info"><b>{title(g)}</b><span className="subline"><Status game={g}/><i/>{g.kind==='other'||g.app===374320?g.owner:g.kind==='xbox'?'Xbox':date(view==='history'?g.versions[0].created:g.info?.modified)}</span></span>
        {g.favorite?<Star className="starred"/>:game?.id===g.id?<ChevronRight/>:null}
      </button>)}
      {!filtered.length&&<div className="list-empty">{!ready?'正在扫描存档…':search?'没有匹配结果':'此处暂无存档'}</div>}
      </div>
      <div className="catalog-bottom"><button disabled={!batch.length||!!busy} onClick={()=>open({type:'backup',items:batch})}><Archive/>批量备份<span>{batch.length}</span></button></div>
    </section>
    <main ref={detail}>
      {!game?<div className="no-selection"><div>{!ready?<LoaderCircle className="spin"/>:view==='nas'?<Server/>:<Gamepad2/>}</div><h2>{!ready?'正在查找本机存档':search?'没有匹配的游戏':view==='history'?'还没有备份版本':view==='auto'?'尚未启用自动备份':view==='nas'?'尚未启用目录同步':'此处暂无存档'}</h2>
        {ready&&<><p>{view==='nas'?'在游戏详情中点击「设置同步」，选择 NAS 共享或网盘同步文件夹。':view==='auto'?'选择支持的游戏，在存档详情中开启退出时备份。':'可以重新扫描，也可以手动添加游戏的存档文件夹。'}</p>
        <button onClick={()=>games.length?navigate('all'):open({type:'add'})}>{games.length?'查看全部存档':'添加游戏'}</button></>}</div>:
        <div className="detail" key={game.id}>
          <section className="hero">
            <Art game={game} hero/>
            <div className="shade"/>
            <button className={'favorite square '+(game.favorite?'marked':'')} title={game.favorite?'取消收藏':'收藏游戏'} aria-label={game.favorite?'取消收藏':'收藏游戏'} onClick={()=>preferences(game,!game.favorite,game.automatic)}><Star/></button>
            <div className="hero-content">
              <div className="kicker">{game.name===title(game)?<><Gamepad2/>{source(game)}</>:game.name}</div>
              <h1>{title(game)}</h1>
              <div className="row hero-actions">
                {game.nas&&<button className="primary" disabled={!!busy} onClick={()=>request({type:'sync',id:game.id,launch:true})}><Play/>同步并启动</button>}
                <button className={game.nas?'glass':'primary'} disabled={!game.info?.count||!!busy} onClick={()=>open({type:'backup',items:[game]})}><Archive/>立即备份</button>
                <button className="glass" disabled={!game.info} onClick={()=>request({type:'reveal',id:game.id})}><FolderOpen/>打开目录</button>
              </div>
            </div>
          </section>
          <section className="section overview">
            <header><h2>存档概览</h2><Status game={game}/><button className="link" disabled={!game.info?.count} onClick={()=>open({type:'files',game})}>查看文件<ChevronRight/></button></header>
            <div className="summary">
              <div className="stats">
                <div><small><Clock3/>最后修改</small><b>{date(game.info?.modified,true)}</b></div>
                <div><small><HardDrive/>存档大小</small><b>{game.info?size(game.info.bytes):'—'}</b></div>
                <div><small><Files/>文件数量</small><b>{game.info?.count??'—'}</b></div>
              </div>
              <button className="path" title={game.path} onClick={()=>request({type:'reveal',id:game.id})}><Folder/><span dir="ltr">{game.path}</span><ArrowUpRight/></button>
            </div>
            {game.error?<p className="protected warn"><CircleAlert/>{game.error}</p>:readOnly(game)?<p className="protected"><LockKeyhole/>{game.kind==='other'?'来自 Windows 用户 '+game.owner:'Xbox 存档容器'}，仅支持备份和导出，原目录受保护。</p>:
            <div className="prefs"><small><Monitor/>{source(game)}{game.kind==='manual'&&!game.versions.length&&<button className="link" onClick={()=>open({type:'remove',game})}>移除目录</button>}</small>
              {game.nas?<small title={game.nas.program}><ShieldCheck/>退出时自动备份并同步</small>:game.exe&&<button role="switch" aria-checked={game.automatic} title={'保持本程序运行，检测到 '+game.exe+' 退出后自动备份'} onClick={()=>preferences(game,game.favorite,!game.automatic)}>退出游戏时自动备份<i/></button>}
            </div>}
            {!readOnly(game)&&syncCard(game)}
          </section>
          <section className="section history">
            <header><h2>版本历史</h2><span className="counter">{game.versions.length}</span>{game.versions.length>0&&<small>{size(game.versions.reduce((n,v)=>n+v.bytes,0))}</small>}</header>
            {game.versions.length?game.versions.map(v=>versionRow(game,v)):<div className="no-history"><div className="empty-symbol"><History/></div><div><b>还没有备份</b><p>首次备份后，可以在这里查看和导出历史版本。</p></div></div>}
          </section>
        </div>}
    </main>
    {busy&&!panel&&<div className="busy" role="status"><span><LoaderCircle className="spin"/>{busy==='scan'?'正在扫描本机存档…':busy==='sync'?'正在校验本地和 NAS 存档…':'正在处理…'}</span></div>}
    {notice.text&&!panel&&<div className={'toast '+(notice.error?'error':'')} role="status">{notice.error?<Info/>:<Check/>}<span>{notice.text}</span><button className="bare square" onClick={()=>setNotice({text:'',error:false})} aria-label="关闭提示"><X/></button></div>}
    {panel&&<Dialogs panel={panel} close={()=>{setPanel(null);if(showError)setNotice({text:'',error:false})}} request={request} busy={!!busy} root={root} failure={showError}/>}
  </div>
}
createRoot(document.getElementById('root')!).render(<App/>)
