import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Archive, ArrowDownToLine, Check, FileCheck2, FolderOpen, LoaderCircle, Monitor, RotateCcw, Server, X } from 'lucide-react'
import { date, size, source, title, totalSize, type Action, type Panel, type Request } from './library'

interface Props { panel:Panel; close:()=>void; request:Request; busy:boolean; root:string; failure:string }
const headings = {add:'添加游戏存档', backup:'创建备份', export:'导出存档', restore:'恢复此版本', remove:'移除手动目录', files:'存档文件', about:'本地备份库',nas:'NAS / 网盘自动同步',conflict:'存档有冲突，请选择版本'}

export default function Dialogs({panel,close,request,busy,root,failure}:Props) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [name,setName]=useState('')
  const [path,setPath]=useState(panel.type==='nas'?panel.folder:'')
  const [program,setProgram]=useState(panel.type==='nas'?panel.game.nas?.program??panel.game.exe:'')
  const [tested,setTested]=useState('')
  const [side,setSide]=useState<'local'|'nas'|null>(null)
  const [note,setNote]=useState('')
  const [error,setError]=useState('')
  const [license,setLicense]=useState('')
  const [files,setFiles]=useState<[string,number,number][]|null>(null)
  const [selected,setSelected]=useState(panel.type==='backup'?panel.items:[])
  const [confirmed,setConfirmed]=useState(false)
  const [choosing,setChoosing]=useState(false)
  const blocked=busy||choosing
  useEffect(()=>{
    const el = dialog.current!
    el.showModal()
    if(panel.type==='about') invoke<string>('license').then(setLicense).catch(e=>setError(String(e)))
    if(panel.type==='files') invoke<[string,number,number][]>('inventory',{id:panel.game.id}).then(setFiles).catch(e=>setError(String(e)))
    return ()=>el.close()
  },[panel])
  async function browse() {
    setChoosing(true)
    try {
      const chosen=await invoke<string|null>('choose_folder')
      if(chosen) {setPath(chosen);setError('')}
    } catch(e) {setError(String(e))} finally {setChoosing(false)}
  }
  async function submit(action:Action) {
    if(await request(action)) close()
  }
  const selectPath = <label>文件夹<div className="field-row"><input placeholder="粘贴完整路径，或点击浏览" value={path} onChange={e=>setPath(e.target.value)} required /><button type="button" onClick={browse} disabled={blocked}><FolderOpen />浏览</button></div></label>
  function submitButton(label:string, icon=<Check/>, disabled=false) {
    return <footer><button type="button" onClick={close} disabled={blocked}>取消</button><button type="submit" className="primary" disabled={blocked||disabled}>{busy?<LoaderCircle className="spin"/>:icon}{label}</button></footer>
  }
  return <dialog ref={dialog} onCancel={e=>{e.preventDefault();if(!blocked)close()}} className={panel.type==='files'?'wide':panel.type==='conflict'||panel.type==='nas'?'network':''}>
    <header><h2>{headings[panel.type]}</h2><button className="bare square" aria-label="关闭" disabled={blocked} onClick={close}><X/></button></header>
    {(error||failure) && <p role="alert">{error||failure}</p>}
    {panel.type==='nas'&&<form onSubmit={e=>{
      e.preventDefault()
      void submit({type:'configure',id:panel.game.id,folder:path.trim(),program:program.trim()})
    }}>
      <h3>{title(panel.game)} · {source(panel.game)}</h3>
      <code>{panel.game.path}</code>
      <label>NAS 共享文件夹或网盘的本地同步目录<div className="field-row">
        <input autoFocus required disabled={blocked} placeholder="\\NAS\共享名\游戏存档" value={path} onChange={e=>{setPath(e.target.value);setTested('')}}/>
        <button type="button" disabled={blocked} onClick={browse}><FolderOpen/>浏览</button>
      </div></label>
      <div className="row check-folder">
        <button type="button" className="link" disabled={blocked||!path.trim()} onClick={async()=>{
          setTested('');setError('')
          if(await request({type:'probe',folder:path.trim()}))setTested(path)
        }}>测试连接</button>
        <small className={tested===path&&path?'good':''}>{tested===path&&path?'目录可读写，文件锁可用':'两台电脑请选择同一个同步目录'}</small>
      </div>
      <label>{panel.game.app?'游戏进程名或程序完整路径':'游戏程序完整路径'}
        <input required disabled={blocked} value={program} placeholder={panel.game.app?'例如 Game.exe':'例如 D:\\Games\\Game.exe'} onChange={e=>setProgram(e.target.value)}/>
      </label>
      <p>{panel.game.app?'填进程名由 Steam 启动，填完整路径则直接启动。':'两台电脑请使用相同的手动游戏名。'}请核对实际游戏进程。</p>
      <p>启用后立即比较进度。请用「同步并启动」进入游戏，保持 SaveVault 运行。退出后先备份，再同步到所选目录的 SaveVault 子文件夹。</p>
      <p>使用网盘时请选择文件已完整下载的普通目录。上传由网盘客户端完成，换机前请等两边同步完毕，避免同时游戏。</p>
      {panel.game.nas&&confirmed&&<p className="warn">关闭后将停止自动同步和待处理的重试，两端文件和本地备份都会保留。</p>}
      <footer>
        {panel.game.nas&&<button type="button" className="link disconnect" disabled={blocked} onClick={()=>confirmed?submit({type:'disconnect',id:panel.game.id}):setConfirmed(true)}>{confirmed?'确认关闭同步':'关闭同步'}</button>}
        <button type="button" disabled={blocked} onClick={close}>取消</button>
        <button className="primary" disabled={blocked||!path.trim()||!program.trim()}>{busy?<LoaderCircle className="spin"/>:<Check/>}{panel.game.nas?'保存并同步':'启用并同步'}</button>
      </footer>
    </form>}
    {panel.type==='conflict'&&<form onSubmit={e=>{
      e.preventDefault()
      if(side)void submit({type:'sync',id:panel.game.id,launch:panel.conflict.launch,
        choice:{local:panel.conflict.local.hash,remote:panel.conflict.remote.hash,take:side}})
    }}>
      <h3>{title(panel.game)}</h3>
      <p>两边进度不同，已暂停同步{panel.conflict.launch?'和启动':''}。请选择要在两边使用的完整存档。</p>
      <div className="choices">
        {(['local','nas'] as const).map(key=>{
          const item=key==='local'?panel.conflict.local:panel.conflict.remote
          return <button key={key} type="button" aria-pressed={side===key} disabled={blocked||!item.info.bytes} onClick={()=>setSide(key)}>
            <b>{key==='local'?<Monitor/>:<Server/>}{key==='local'?'使用本地版本':'使用 NAS / 网盘版本'}{side===key&&<Check/>}</b>
            <small>{item.device}</small>
            <strong>{item.info.bytes?date(item.info.modified,true):'空目录，禁止覆盖'}</strong>
            <span>{item.info.count} 个文件　·　{size(item.info.bytes)}</span>
            <small>SHA-256　{item.hash.slice(0,12)}</small>
          </button>
        })}
      </div>
      <p>使用同步目录的版本时，先备份本地再替换存档，包括移除仅本地存在的存档文件。双方旧进度均可在版本历史中找回。</p>
      <footer>
        <button type="button" disabled={blocked} onClick={close}>稍后决定</button>
        <button type="submit" className="primary" disabled={blocked||!side}>{busy?<LoaderCircle className="spin"/>:<Check/>}{panel.conflict.launch?'确认同步并启动':'确认同步'}</button>
      </footer>
    </form>}
    {panel.type==='add' && <form onSubmit={e=>{e.preventDefault(); void submit({type:'add',name,path:path.trim()})}}>
      <p>选择游戏专用的存档目录。后续备份会包含其中的子目录和文件。</p>
      <label>游戏名称<input autoFocus required maxLength={80} value={name} onChange={e=>setName(e.target.value)} placeholder="例如，星露谷物语"/></label>
      {selectPath}{submitButton('添加到存档库',<Check/>,!name.trim()||!path.trim())}
    </form>}
    {panel.type==='backup' && <form onSubmit={e=>{e.preventDefault();void submit({type:'backup',ids:selected.map(g=>g.id),note})}}>
      {panel.items.length===1 ? <><h3>{title(panel.items[0])}</h3><code>{panel.items[0].path}</code></> : <>
        <div className="row between"><b>已选 {selected.length} / {panel.items.length} 个目录</b><button type="button" className="link" onClick={()=>setSelected(selected.length===panel.items.length?[]:panel.items)}>{selected.length===panel.items.length?'取消全选':'全选'}</button></div>
        <div className="picks">{panel.items.map(game=><label key={game.id} title={game.path}><input type="checkbox" checked={selected.includes(game)} onChange={e=>setSelected(e.target.checked?[...selected,game]:selected.filter(g=>g!==game))}/><span>{title(game)}<small>{source(game)} · {game.path.split('\\').pop()}</small></span><small>{size(game.info!.bytes)}</small></label>)}</div>
      </>}
      <label>备份备注 <small>选填</small><input autoFocus maxLength={160} value={note} onChange={e=>setNote(e.target.value)} placeholder="例如，挑战最终首领前"/></label>
      <p>请先退出游戏。预计占用 {size(totalSize(selected))}，备份完成后会校验文件。</p>
      {submitButton('确认备份',<Archive/>,!selected.length)}
    </form>}
    {panel.type==='restore' && <form onSubmit={e=>{e.preventDefault();void submit({type:'restore',id:panel.game.id,version:panel.version.id})}}>
      <h3>{title(panel.game)} · {date(panel.version.created,true)}</h3>
      <p>将写入 {panel.version.count} 个文件，覆盖同名文件，保留目录中其他文件。现有文件会先备份到版本历史。</p>
      <code>{panel.game.path}</code>
      <label className="consent"><input required type="checkbox" checked={confirmed} onChange={e=>setConfirmed(e.target.checked)}/>我已退出游戏，暂停云同步，并确认恢复目录正确</label>
      {submitButton('确认恢复',<RotateCcw/>,!confirmed)}
    </form>}
    {panel.type==='export' && <form onSubmit={e=>{e.preventDefault();void submit({type:'export',id:panel.game.id,version:panel.version.id,base:path.trim()})}}>
      <h3>{title(panel.game)} · {date(panel.version.created,true)}</h3>
      <p>导出 {panel.version.count} 个文件到新的子文件夹。可选择本地硬盘或可写的网络共享目录。已有同名目录会保留。</p>
      {selectPath}{submitButton('导出文件',<ArrowDownToLine/>,!path.trim())}
    </form>}
    {panel.type==='remove' && <form onSubmit={e=>{e.preventDefault();void submit({type:'remove',id:panel.game.id})}}>
      <p>仅从存档库移除「{title(panel.game)}」的目录记录，原文件会保留。</p><code>{panel.game.path}</code>{submitButton('确认移除')}
    </form>}
    {panel.type==='files' && <><h3>{title(panel.game)} · {source(panel.game)}</h3><code>{panel.game.path}</code>
      <div className="file-list">{files?.map(([file,bytes,time])=><div key={file}><FileCheck2/><b title={file}>{file}</b><small>{size(bytes)}</small><time>{date(time,true)}</time></div>)}{!files&&!error&&<p>正在读取目录…</p>}{files?.length===0&&<p>当前目录为空</p>}</div>
      <footer><button className="primary" onClick={()=>request({type:'reveal',id:panel.game.id})}><FolderOpen/>打开源目录</button></footer></>}
    {panel.type==='about' && <>
      <p>SaveVault 0.2.0 · Windows 桌面版</p><code>{root}\backups</code>
      <p>在游戏详情中设置 NAS 同步，或从版本历史导出到其他硬盘。迁移整个备份库时请一并复制它的上级目录和数据库。</p>
      <p>启动时按内置规则扫描当前用户及 Steam 游戏目录，额外查找其他 Windows 用户的《黑暗之魂 III》存档。其他用户和 Xbox 容器仅支持备份、校验与导出。</p>
      <p>开启 NAS 同步后请用「同步并启动」检查进度。直接从 Steam 启动时仅检测退出。保持本程序运行，即可在退出游戏后自动备份。历史版本不会自动清理。</p>
      <details><summary>Ludusavi Manifest · 目录规则许可</summary><pre>{license}</pre></details>
      <footer><button className="primary" onClick={()=>request({type:'reveal'})}><FolderOpen/>打开备份库</button></footer></>}
  </dialog>
}
