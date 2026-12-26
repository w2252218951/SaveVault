import { invoke } from '@tauri-apps/api/core'

export type Kind = 'local' | 'steam' | 'xbox' | 'other' | 'manual'
export type View = Kind | 'all' | 'favorite' | 'unprotected' | 'auto' | 'history' | 'nas'
export type Version = { id: number; created: number; note: string; count: number; bytes: number; kind: 'manual'|'auto'|'safety'|'sync' }
type Stats = { count:number; bytes:number; modified:number }
type Binding = { folder:string; program:string; checked:number|null; message:string; status:'ready'|'synced'|'pending'|'conflict'|'error' }
type Summary = { hash:string; device:string; info:Stats }
export type Conflict = { id:number; local:Summary; remote:Summary; launch:boolean }
export type Game = {
  id: number; app: number; name: string; kind: Kind; owner: string; exe: string; path: string
  info: Stats | null; nas: Binding | null
  error: string | null; favorite: boolean; automatic: boolean; versions: Version[]
}
export type Action =
  | { type:'scan'|'list' }
  | { type:'probe'; folder:string }
  | { type:'configure'; id:number; folder:string; program:string }
  | { type:'disconnect'; id:number }
  | { type:'sync'; id:number; launch:boolean; choice?:{take:'nas'|'local';local:string;remote:string} }
  | { type:'add'; name:string; path:string }
  | { type:'remove'; id:number }
  | { type:'prefs'; id:number; favorite:boolean; automatic:boolean }
  | { type:'backup'; ids:number[]; note:string }
  | { type:'restore'|'verify'; id:number; version:number }
  | { type:'export'; id:number; version:number; base:string }
  | { type:'reveal'; id?:number; version?:number }
export type Reply = { games:Game[] | null; root:string; message:string; selected:number|null; failed:boolean; conflict:Conflict|null }
export type Request = (action:Action, quiet?:boolean) => Promise<boolean>
export type Panel =
  | { type:'add'|'about' }
  | { type:'nas'; game:Game; folder:string }
  | { type:'conflict'; game:Game; conflict:Conflict }
  | { type:'backup'; items: Game[] }
  | { type:'restore'|'export'; game: Game; version: Version }
  | { type:'remove'|'files'; game: Game }

export const views:Record<View,string> = {
  all:'全部存档',favorite:'我的收藏',unprotected:'尚未备份',auto:'自动备份',history:'备份历史',nas:'NAS / 网盘',
  local:'本机目录',steam:'Steam',xbox:'Xbox',other:'其他用户',manual:'手动添加',
}
const titles:Record<number,string> = {
  374320:'黑暗之魂 III',1245620:'艾尔登法环',814380:'只狼：影逝二度',2358720:'黑神话：悟空',
  1623730:'幻兽帕鲁',3489700:'剑星',1971650:'歧路旅人 II',1145360:'哈迪斯',3167020:'逃离鸭科夫',
  883710:'生化危机 2 重制版',1293830:'极限竞速：地平线 4',2407270:'无限机兵',2288340:'皇牌空战 8',
  1876890:'逸剑风云决',3117820:'苏丹的游戏',2627260:'忍者龙剑传 4',553850:'绝地潜兵 2',
  3017860:'毁灭战士：黑暗时代',3010850:'战争机器：事变日',780310:'银河破裂者',
}
export const title = (g:Game) => titles[g.app] || g.name
export const readOnly = (g:Game) => g.kind==='other'||g.kind==='xbox'
export const source = (g: Game) => g.kind === 'other' ? '其他用户 · ' + g.owner : views[g.kind]
export const versionName = (v: Version) => ({manual:'手动备份', safety:'恢复前备份', auto:'自动备份',sync:'NAS 同步'})[v.kind]
export const totalSize = (games:Game[]) => games.reduce((n,g)=>n+(g.info?.bytes || 0),0)
export function size(n:number) {
  const i = n ? Math.min(Math.floor(Math.log(n)/Math.log(1024)),4) : 0
  return Number((n/1024**i).toFixed(i > 1 ? 2 : i)) + ' ' + ['B','KiB','MiB','GiB','TiB'][i]
}
export function date(time?:number, withTime=false) {
  if (!time) return '暂无记录'
  const d=new Date(time)
  const pad=(n:number)=>String(n).padStart(2,'0')
  return d.getFullYear()+'.'+pad(d.getMonth()+1)+'.'+pad(d.getDate())+(withTime?'  '+pad(d.getHours())+':'+pad(d.getMinutes()):'')
}
export function matches(g:Game, view:View, search:string) {
  if (view === 'favorite' && !g.favorite || view==='unprotected' && g.versions.length || view==='auto' && !g.automatic && !g.nas || view==='history' && !g.versions.length || view==='nas' && !g.nas) return false
  if (!['all','favorite','unprotected','auto','history','nas'].includes(view) && g.kind!==view) return false
  const alias = g.app === 374320 ? '黑暗之魂3 黑暗之魂三 黑魂3 黑魂三 魂3 魂三 ds3 ds30000.sl2 darksouls3' : ''
  return [title(g),g.name,g.path,alias,source(g),g.app].join(' ').toLowerCase().includes(search.toLowerCase().trim())
}
const images = new Map<string, Promise<string|null>>()
export function artwork(app: number, hero:boolean) {
  const key = app+'-'+hero
  if (!images.has(key)) images.set(key, invoke<string|null>('artwork',{app,hero}).catch(()=>null))
  return images.get(key)!
}
