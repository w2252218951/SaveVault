// Build the offline directory subset. Steam app IDs are also used for local artwork.
import { readFileSync, writeFileSync } from 'node:fs'
import { parse } from 'yaml'

const text = readFileSync(process.argv[2], 'utf8')
const output = []
const paths = new Set()
// Handle entries individually so the full document never needs a YAML syntax tree in memory.
for (const block of text.split(/\n(?=\S)/)) {
  if (!block.includes('  files:') || !block.includes(' - save')) continue
  const [[name, game]] = Object.entries(parse(block))
  const id = game.steam?.id || 0
  const executable = Object.keys(game.launch || {}).map(f => f.split('/').at(-1))
    .find(f => /^[^<>*?]+\.exe$/i.test(f)) || ''
  for (let [path, value] of Object.entries(game.files || {})) {
    if (!value.tags?.includes('save') || (value.when && !value.when.some(w => !w.os || w.os === 'windows'))) continue
    if (!/^<(winAppData|winLocalAppData|winDocuments|home|root|base)>\//.test(path)) continue
    if (path.startsWith('<home>/') && !/^<home>\/(AppData\/LocalLow|Saved Games)\//i.test(path)) continue
    if (path.startsWith('<root>/') && !/^<root>\/userdata\/<storeUserId>\/\d+\/remote$/i.test(path)) continue
    if (path.startsWith('<base>/') && !id) continue
    if (/\/(saves?|savegames?|savedata)\/[^/]+\.(sav|sl2|save|dat)$/i.test(path)) path = path.slice(0, path.lastIndexOf('/'))
    if (id === 814380) path = path.replace(/\/S0000\.sl2$/, '')
    if (id === 2358720) path = path.replace(/\/\*\.sav$/, '')
    // Avoid parent data folders, caches, the registry, executable trees and ambiguous globs.
    const rel = path.slice(path.indexOf('/') + 1).replaceAll('<storeUserId>', '_')
    if (/[<>:*?|"\\]|(^|\/)\.{1,2}(\/|$)|\/\/|\.[a-z0-9]{1,6}$|\/$/i.test(rel)) continue
    if (/^(Steam|My Games|Saved Games|Documents|AppData\/LocalLow|Packages|Microsoft|Games|UserData|SaveGames?|Saves?|Saved|Unity|EA Games|Ubisoft|Config|_)(\/(_|Saves?|Saved))?$/i.test(rel)) continue
    if (rel.toLowerCase().includes('savegamesbackup') || paths.has(path.toLowerCase())) continue
    paths.add(path.toLowerCase())
    output.push([name, id, path, executable])
  }
}
if (!output.some(row => row[1] === 374320)) throw Error('Missing Dark Souls III')
writeFileSync(new URL('../src-tauri/rules.json', import.meta.url), '[\n' + output.map(r => JSON.stringify(r)).join(',\n') + '\n]\n')
console.log(output.length, 'directory rules for', new Set(output.map(r => r[0])).size, 'titles')
