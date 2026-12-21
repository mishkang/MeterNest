const { createHash } = require('node:crypto')
// Runs only in the installed WorkBuddy runtime's Node mode, never its app main.
// Keys/tokens stay inside this short-lived process; stdout returns display data.
const fs = require('node:fs/promises')
const { constants } = require('node:fs')
const { createInterface } = require('node:readline')
const path = require('node:path')
const { attachClientIcons } = require('./workbuddy-icons')

const ORIGINS = new Set(['https://www.workbuddy.cn', 'https://www.workbuddy.ai', 'https://www.codebuddy.ai',
  'https://wb.tencentbuddy.com', 'https://copilot.tencent.com'])
const MESSAGES = {
  AUTH_REQUIRED: '请先在 WorkBuddy 中登录一次，再刷新积分。',
  AUTH_EXPIRED: 'WorkBuddy 登录凭据已过期，请打开 WorkBuddy 重新登录后再查询。未自动刷新或修改登录状态。',
  UNSUPPORTED_RUNTIME: '当前 WorkBuddy 版本暂不支持退出后的积分查询。',
  UNSUPPORTED_ACCOUNT: '暂不支持此 WorkBuddy 企业账号的独立积分查询。',
  NETWORK_ERROR: 'WorkBuddy 积分查询失败，请检查网络后重试。',
  SESSION_CHANGED: 'WorkBuddy 正在更新本机登录凭据，将自动重新查询。',
  QUERY_TIMEOUT: 'WorkBuddy 积分查询超时，请检查网络后重试。'
}
function failure(code) { return Object.assign(new Error(MESSAGES[code]), { code }) }
async function readJson(file, io, maxBytes = 256 * 1024) {
  const handle = await io.open(file, constants.O_RDONLY | (constants.O_NOFOLLOW || 0))
  try {
    const stat = await handle.stat()
    if (!stat.isFile() || stat.size > maxBytes || (process.getuid && (stat.uid !== process.getuid() || stat.mode & 0o022))) throw failure('AUTH_REQUIRED')
    const body = await handle.readFile('utf8')
    if (Buffer.byteLength(body) > maxBytes) throw failure('AUTH_REQUIRED')
    return JSON.parse(body)
  } finally { await handle.close() }
}
async function loggedOut(file, io) {
  try { await io.lstat(`${file}.logged-out`); return true } catch (error) { if (error.code === 'ENOENT') return false; throw error }
}
async function readProductConfig(configDir, io) {
  const directory = path.join(configDir, 'cache')
  try { return await readJson(path.join(directory, 'acc-product-config-v3.json'), io, 2 * 1024 * 1024) }
  catch (error) { if (error.code !== 'ENOENT') throw error }
  // Since 5.9.3 each desktop process writes a private, uniquely named cache.
  // Only inspect exact cache names; never execute product configuration code.
  const names = (await io.readdir(directory)).filter(name => /^acc-product-config-v3-\d+-[0-9a-f-]+\.json$/.test(name))
  if (!names.length || names.length > 200) throw failure('UNSUPPORTED_RUNTIME')
  const files = await Promise.all(names.map(async name => {
    const file = path.join(directory, name)
    const stat = await io.lstat(file)
    return { file, time: stat.mtimeMs, regular: stat.isFile() }
  }))
  const latest = files.filter(file => file.regular).sort((a, b) => b.time - a.time)[0]
  if (!latest) throw failure('UNSUPPORTED_RUNTIME')
  return readJson(latest.file, io, 2 * 1024 * 1024)
}
function storageLoggerGet() {
  try { return process._linkedBinding('electron_browser_workbuddy_storage').loggerGet() }
  catch { return require('electron').workbuddyStorage.loggerGet() }
}
function loadLegacyCrypto(root, load = require) {
  try {
    // WorkBuddy 5.9 moved crypto out of app-lifetime-job into dist.js. Only
    // initialize the crypto module; never load the desktop entry or migrations.
    const legacy = load(path.join(root, 'main', 'app-lifetime-job.js'))
    if ([legacy.D, legacy.G, legacy.K].every(value => typeof value === 'function')) {
      legacy.D()
      if (typeof legacy.R !== 'function') return null
      return { normalize: legacy.G, Crypto: legacy.R, parseEnvelope: legacy.K }
    }
    const current = load(path.join(root, 'main', 'dist.js'))
    if (![current.s, current.T, current.E].every(value => typeof value === 'function')) return null
    current.s()
    if (typeof current.v !== 'function') return null
    return { normalize: current.T, Crypto: current.v, parseEnvelope: current.E }
  } catch { return null }
}
function loadModernCrypto(root, configDir, load = require) {
  try {
    // WorkBuddy 5.11 moved the at-rest implementation from dist.js to src.js
    // and exposes it through credential-protection.js.
    const protection = load(path.join(root, 'main', 'credential-protection.js'))
    if (![protection._, protection.t, protection.v, protection.b].every(value => typeof value === 'function')) return null
    protection.t()
    let normalize, loadKeyblob, keyblobPath
    if ([protection.B, protection.R, protection.L].every(value => typeof value === 'function')) {
      // WorkBuddy 5.13 exports the key helpers from credential-protection.
      normalize = protection.B
      loadKeyblob = protection.R
      keyblobPath = protection.L
    } else {
      const src = load(path.join(root, 'main', 'src.js'))
      if (![src._, src.t, src.f, src.d].every(value => typeof value === 'function')) return null
      src.t()
      normalize = src._
      loadKeyblob = src.f
      keyblobPath = src.d
    }
    const capabilities = normalize(storageLoggerGet())
    if (capabilities?.symmetric?.status !== 'available') return null
    const bootstrap = { policy: 'fields', symmetricKey: capabilities.symmetric.value }
    if (capabilities.developerPublicKey?.status === 'available') bootstrap.developerPublicKey = capabilities.developerPublicKey.value
    try {
      const keyblob = loadKeyblob({ keyblobPath: keyblobPath(configDir), protectorKey: capabilities.symmetric.value, createIfMissing: false })
      if (keyblob?.status === 'available') bootstrap.userKey = keyblob.value
    } catch { /* Standard field encryption only needs the symmetric key. */ }
    try { protection._(bootstrap) }
    finally {
      capabilities.symmetric.value.key.fill(0)
      bootstrap.userKey?.key.fill(0)
    }
    const fieldCodec = protection.v({ purpose: 'workbuddy-user-settings', resourceId: 'settings/user', scope: 'field' })
    return {
      modern: true,
      fieldCodec,
      dispose() { fieldCodec.dispose(); protection.b() }
    }
  } catch { return null }
}
function runtimeExtras(root) {
  try {
    const { fetch, Agent } = require(path.join(root, 'node_modules', 'undici'))
    let userAgent = ''
    try {
      const version = require(path.join(root, 'package.json')).version
      const cliVersion = require(path.join(root, 'cli', 'package.json')).version
      if (/^\d+\.\d+\.\d+[\w.-]*$/.test(version) && /^\d+\.\d+\.\d+[\w.-]*$/.test(cliVersion)) userAgent = `WorkBuddy/${version} CLI/${cliVersion}`
    } catch { /* Older runtimes can still provide the existing credit query. */ }
    return { fetch, Agent, userAgent }
  } catch { return null }
}
function getRuntime(root, configDir) {
  try {
    const extras = runtimeExtras(root)
    if (!extras) throw failure('UNSUPPORTED_RUNTIME')
    const core = loadLegacyCrypto(root)
    if (core) {
      // Native getter only. Never call loggerIn/loggerOut or create a keyblob.
      const keys = core.normalize(storageLoggerGet())
      if (keys.symmetric.status !== 'available') throw failure('UNSUPPORTED_RUNTIME')
      let codec
      try { codec = new core.Crypto(keys.symmetric.value) } finally { keys.symmetric.value.key.fill(0) }
      return { codec, parseEnvelope: core.parseEnvelope, ...extras }
    }
    const modern = loadModernCrypto(root, configDir)
    if (modern) return { ...modern, ...extras }
    throw failure('UNSUPPORTED_RUNTIME')
  } catch { throw failure('UNSUPPORTED_RUNTIME') }
}
function decodeField(value, runtime, fieldPath = '/value') {
  if (typeof value === 'string') return value
  if (value?.$wbEncrypted !== 1 || typeof value.envelope !== 'string' || value.envelope.length > 65536) throw failure('UNSUPPORTED_RUNTIME')
  if (runtime.fieldCodec) {
    const decoded = runtime.fieldCodec.decode({ value }, [{ path: ['value'], fieldPath }])
    if (typeof decoded?.value?.value !== 'string') throw failure('UNSUPPORTED_RUNTIME')
    return decoded.value.value
  }
  if (value.scheme) throw failure('UNSUPPORTED_RUNTIME')
  const encrypted = Buffer.from(value.envelope, 'base64')
  if (encrypted.toString('base64') !== value.envelope) throw failure('UNSUPPORTED_RUNTIME')
  const plain = runtime.codec.open(runtime.parseEnvelope(encrypted), { framing: 'field' })
  try { return plain.toString('utf8') } finally { plain.fill(0) }
}
// Only this adapter runs in WorkBuddy's Electron process. It keeps the vendor's
// credential codec, keys and authenticated request headers inside that process.
const SUMMARY_PATH = '/billing/meter/get-user-resource-summary'
const PAID_PATH = '/billing/meter/get-user-resource-paid-packages'
const FREE_PATH = '/billing/meter/get-user-resource-free-packages'
const STATUS_PATH = '/v2/billing/meter/checkin-activity-status'
const CLAIM_PATH = '/v2/billing/meter/daily-checkin'
const ROUTES = {
  credits: [SUMMARY_PATH, PAID_PATH, FREE_PATH],
  summary: [SUMMARY_PATH],
  models: ['/v3/config'],
  checkin: [STATUS_PATH, CLAIM_PATH, SUMMARY_PATH],
  'checkin-status': [STATUS_PATH, SUMMARY_PATH]
}
async function startSession({ root, sharedDir, configDir, kind, expectedAccountKey }) {
  if (kind !== 'identity' && !Object.hasOwn(ROUTES, kind)) throw failure('UNSUPPORTED_RUNTIME')
  const authPath = path.join(sharedDir, 'auth', 'workbuddy-desktop.info')
  let session
  try {
    if (await loggedOut(authPath, fs)) throw failure('AUTH_REQUIRED')
    session = await readJson(authPath, fs)
  } catch { throw failure('AUTH_REQUIRED') }
  if (!session?.account?.uid || !session.auth?.accessToken) throw failure('AUTH_REQUIRED')
  if (session.account.enterpriseId) throw failure('UNSUPPORTED_ACCOUNT')
  if (!Number.isFinite(session.auth.expiresAt) || session.auth.expiresAt <= Date.now() + 5000) throw failure('AUTH_EXPIRED')
  let config
  try { config = await readProductConfig(configDir, fs) }
  catch { throw failure('UNSUPPORTED_RUNTIME') }
  const endpoint = config?.endpoint
  if (!ORIGINS.has(endpoint) || config.enterpriseId || config.authentication?.id !== 'workbuddy-desktop') throw failure('UNSUPPORTED_RUNTIME')
  const accountKey = createHash('sha256').update('workbuddy:' + endpoint + ':' + session.account.uid).digest('hex')
  if (kind === 'identity') return { info: { accountKey } }
  if (['checkin', 'checkin-status'].includes(kind) && (endpoint !== 'https://www.workbuddy.cn' || expectedAccountKey !== accountKey)) throw failure(expectedAccountKey !== accountKey ? 'SESSION_CHANGED' : 'UNSUPPORTED_ACCOUNT')
  const runtime = getRuntime(root, configDir)
  let dispatcher
  const close = async () => {
    try { if (runtime.dispose) runtime.dispose(); else runtime.codec?.dispose() }
    finally { await dispatcher?.destroy().catch(() => {}) }
  }
  try {
    if (kind === 'models' && !runtime.userAgent) throw failure('UNSUPPORTED_RUNTIME')
    const token = decodeField(session.auth.accessToken, runtime, '/auth/accessToken')
    if (!token || token.length > 65536 || /[\r\n]/.test(token)) throw failure('AUTH_REQUIRED')
    const identity = session.account.nickname ? decodeField(session.account.nickname, runtime, '/account/nickname') : ''
    dispatcher = new runtime.Agent()
    const headers = { Authorization: `Bearer ${token}`, 'X-User-Id': String(session.account.uid),
      'Content-Type': 'application/json', Accept: 'application/json', 'Cache-Control': 'no-cache' }
    if (session.auth.domain) headers['X-Domain'] = String(session.auth.domain)
    const validate = async (final = false) => {
      if (await loggedOut(authPath, fs)) throw failure('AUTH_REQUIRED')
      let current
      try { current = await readJson(authPath, fs) } catch { throw failure('AUTH_REQUIRED') }
      if (current.account?.uid !== session.account.uid || !current.auth?.accessToken) throw failure(final ? 'AUTH_REQUIRED' : 'SESSION_CHANGED')
      if (JSON.stringify(current.auth.accessToken) !== JSON.stringify(session.auth.accessToken)) throw failure('SESSION_CHANGED')
    }
    let claimAttempted = false
    const request = async (route, body) => {
      if (!ROUTES[kind].includes(route)) throw failure('NETWORK_ERROR')
      if (route === CLAIM_PATH) {
        if (claimAttempted) throw failure('NETWORK_ERROR')
        await validate()
        claimAttempted = true
      }
      const models = route === '/v3/config'
      const response = await runtime.fetch(endpoint + route, {
        method: models ? 'GET' : 'POST', headers: models ? { ...headers, 'User-Agent': runtime.userAgent,
          'X-Product': config.deploymentType || 'SaaS', 'X-Requested-With': 'XMLHttpRequest' } : headers,
        ...(models ? {} : { body: JSON.stringify(body ?? {}) }), dispatcher, redirect: 'error',
        credentials: 'omit', signal: AbortSignal.timeout(10000)
      })
      if ([401, 403].includes(response.status)) throw failure('AUTH_EXPIRED')
      if (!response.ok) throw failure('NETWORK_ERROR')
      const reader = response.body.getReader()
      let size = 0
      const chunks = []
      try {
        for (;;) {
          const { done, value } = await reader.read()
          if (done) break
          size += value.byteLength
          if (size > (models ? 4 : 1) * 1024 * 1024) throw failure('NETWORK_ERROR')
          chunks.push(Buffer.from(value))
        }
      } finally { await reader.cancel().catch(() => {}) }
      const result = JSON.parse(Buffer.concat(chunks).toString('utf8'))
      if (models && result?.data) {
        result.data = { ...result.data, agents: result.data.agents || config.agents,
          productFeatures: { ...result.data.productFeatures,
            EnableAutoModelTiers: config.productFeatures?.EnableAutoModelTiers ?? result.data.productFeatures?.EnableAutoModelTiers } }
      }
      return result
    }
    const icons = async models => {
      if (kind !== 'models' || !Array.isArray(models) || models.length > 1000) throw failure('NETWORK_ERROR')
      const items = models.map(({ id, name, hasIcon }) => ({ id: String(id).slice(0, 160), name: String(name).slice(0, 160), hasIcon: hasIcon === true }))
      await attachClientIcons(root, items, fs)
      return items.map(({ iconUrl, iconTemplate }) => ({ iconUrl, iconTemplate }))
    }
    return { info: { accountKey, identity }, request, validate, icons, close }
  } catch (error) {
    await close().catch(() => {})
    throw error
  }
}

if (require.main === module) {
  for (const level of ['log','info','warn','error','debug']) console[level] = () => {}
  let session
  const input = createInterface({ input: process.stdin, crlfDelay: Infinity })
  const run = async () => {
    for await (const line of input) {
      let message
      let finished = false
      try {
        if (line.length > 524288) throw failure('UNSUPPORTED_RUNTIME')
        const command = JSON.parse(line)
        let data
        if (!session) {
          session = await startSession(command)
          data = session.info
        } else if (command.action === 'request' && session.request) {
          data = await session.request(command.route, command.body)
        } else if (command.action === 'icons' && session.icons) {
          data = await session.icons(command.items)
        } else if (command.action === 'verify') {
          await session.validate?.(true)
          await session.close?.().catch(() => {})
          session = null
          finished = true
          data = null
        } else { throw failure('UNSUPPORTED_RUNTIME') }
        message = { ok: true, data }
      } catch (error) {
        message = { ok: false, code: Object.hasOwn(MESSAGES,error.code) ? error.code : (session ? 'NETWORK_ERROR' : 'UNSUPPORTED_RUNTIME') }
      }
      await new Promise(resolve => process.stdout.write(JSON.stringify(message) + '\n', resolve))
      if (finished) break
    }
  }
  run().finally(() => session?.close?.()).then(() => process.exit(0), () => process.exit(1))
}
