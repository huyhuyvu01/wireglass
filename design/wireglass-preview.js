const $ = id => document.getElementById(id)
const mirror = $('screen')
const stage = $('stage')
const sampleSurface = $('sample-surface')
const gestures = [...document.querySelectorAll('[data-gesture]')]
const gripTravel = 54
const tapTolerance = 16
const orientations = ['Portrait','Landscape right','Portrait inverted','Landscape left']
const shortOrientations = ['Portrait','Right','Inverted','Left']
const rotationKeys = [['rotate-left',-90],['rotate-right',90]]
const devices = {
  phone: { name:'iPhone 15 Plus', type:'iPhone', system:'iOS 27.0.1', icon:'phone_iphone', width:1290, height:2796, curve:50 },
  tablet: { name:'iPad Air', type:'iPad', system:'iPadOS 27.0.1', icon:'tablet_mac', width:1640, height:2360, curve:22 },
  long: { name:'Living-room iPhone for testing the portrait and landscape controls', type:'iPhone', system:'iOS 27.0.1', icon:'phone_iphone', width:1290, height:2796, curve:50 }
}
const help = {
  ready: ['Ready', 'Ready to mirror', device => 'Unlock your '+device.type+', then start mirroring.', 'idle', 'Connect'],
  absent: ['No USB device', 'Connect over USB', () => 'Plug in an iPhone or iPad with a USB data cable.', 'idle', 'Rescan'],
  discovering: ['Scanning USB', 'Looking for USB devices', () => 'Keep the device plugged in and unlocked.', 'working'],
  service: ['USB service offline', 'Start the USB service', () => 'After it starts, rescan for devices.', 'error', 'Rescan'],
  trust: ['Trust required', 'Trust this computer', device => 'On your '+device.type+', tap Trust and enter your passcode. Mirroring starts after confirmation.', 'warn'],
  developer: ['Developer Mode required', 'Turn on Developer Mode', () => '', 'warn', 'Retry'],
  connecting: ['Connecting', 'Connecting over USB', () => 'Keep the device unlocked while the connection opens.', 'working','Cancel'],
  prepare: ['Preparing device', 'Preparing developer support', () => 'Keep the device connected. Preparation can take a few minutes.', 'working','Cancel'],
  reconnect: ['Waiting for USB', 'Reconnect the device', device => 'Plug the same '+device.type+' back in. Mirroring resumes automatically.', 'warn'],
  busy: ['Screen busy', 'Device screen is busy', () => 'Stop other mirroring or screen recording, then retry.', 'error', 'Retry']
}
const sessionStates = ['live','trust','developer','connecting','prepare','reconnect','busy']
const unlistedStates = ['absent','discovering','service']
const paired = new Set(['phone','tablet'])
const dimStatuses = {
  pending:['Dimming','Dimming device','Sending the dim request over USB.'],
  sent:['Dim sent','Dim request sent','Raise brightness in Control Center.'],
  failed:['Dim unconfirmed','Dimming timed out','Check brightness in Control Center.']
}
const panelFocus = {settings:'wheel-zoom',stream:'stream',brightness:'brightness'}
const shortcutAcks = new Map()
const viewerWindow = document.querySelector('.window')
const workarea = $('workarea')
const commandStrip = document.querySelector('.session-bar')
const trustTopicButtons = [...document.querySelectorAll('[data-trust-topic]')]
const usbArt = {
  iPhone: {open:'assets/usb-open.webp',seated:'assets/usb-seated.webp'},
  iPad: {open:'assets/tablet-open.webp',seated:'assets/tablet-seated.webp'},
  service:'assets/host-seated.webp'
}
const photos = {
  lake:['Iceberg Lake','Glacier National Park'],
  info:['About this lake','Glacier National Park'],
  saved:['Saved photos','Iceberg Lake'],
  library:['Photo library','Glacier National Park'],
  home:['Home','Photo library']
}
const query = new URLSearchParams(location.search)
let deviceId = Object.hasOwn(devices,query.get('device')) ? query.get('device') : 'phone'
let state
let rotation = query.get('orientation') === 'landscape' ? 90 : 0
let popup, contact, blockedClick, connectTimer, dimTimer, dimBadgeTimer, scanTimer, pinchTimer
let setupTimer, trustTimer
let zoom = 1
let displayScale = 1
let pan = {x:0,y:0}
let sampleView = 'photo'

function icon(name) {
  const span = document.createElement('span')
  span.className = 'icon'
  span.setAttribute('aria-hidden','true')
  span.textContent = name
  return span
}

function showPhoto(selected) {
  const [title,subtitle] = photos[selected]
  const nextView = selected === 'library' || selected === 'home' ? selected : 'photo'
  if(nextView !== sampleView){
    resetZoom()
    sampleView = nextView
  }
  for(const view of ['photo','library','home']){
    $('sample-'+view).hidden = view !== sampleView
  }
  $('photo-title').textContent = title
  $('photo-subtitle').textContent = subtitle
  $('photo-details').hidden = selected !== 'info' && selected !== 'saved'
  for(const item of document.querySelectorAll('[data-photo]')){
    item.setAttribute('aria-pressed',String(item.dataset.photo === selected))
  }
}

function fitRim() {
  if(state !== 'live') return
  const device = devices[deviceId]
  const recordedWidth = rotation%180 === 0 ? device.width : device.height
  const fittedWidth = mirror.getBoundingClientRect().width
  mirror.style.setProperty('--corner-size',device.curve*fittedWidth/recordedWidth+'px')
  displayScale = fittedWidth/sampleSurface.clientWidth
  sampleSurface.style.setProperty('--display-scale',displayScale)
}
const placement = new ResizeObserver(() => {
  fitRim()
  placeShortcut()
  alignPopup()
  if(zoom > 1) applyZoom()
})
placement.observe(mirror)
placement.observe(stage)

function showDim(status) {
  const button = $('brightness-button')
  const details = Object.hasOwn(dimStatuses,status) ? dimStatuses[status] : null
  const [label,title,message] = details ?? ['','','']
  button.hidden = !details
  button.dataset.status = status ?? ''
  clearTimeout(dimBadgeTimer)
  button.removeAttribute('data-expired')
  button.setAttribute('aria-label',label)
  button.title = title
  button.lastElementChild.textContent = label
  $('brightness-copy').textContent = message
  $('brightness-title').textContent = title
  $('retry-dim').hidden = status !== 'failed'
  alignPopup()
  if(details) $('announce').textContent = title+'. '+message
  if(status === 'failed') $('sample-state').value = 'dim-failed'
  if(status === 'sent'){
    $('sample-state').value = 'live'
    dimBadgeTimer = setTimeout(() => {
      button.dataset.expired = ''
      clearExpiredDim()
    },4200)
  }
}

function clearExpiredDim() {
  const badge = $('brightness-button')
  if(badge.hasAttribute('data-expired') && popup?.panel.id !== 'brightness' && document.activeElement !== badge) showDim()
}

function updatePicker() {
  const list = $('device-options')
  list.replaceChildren()
  const active = sessionStates.includes(state)
  const waitingForDevice = state === 'reconnect'
  const attached = unlistedStates.includes(state) ? [] : Object.entries(devices)
    .filter(([id]) => !waitingForDevice || id !== deviceId)
  const listed = waitingForDevice ? [[deviceId,devices[deviceId]],...attached] : attached
  for(const [id,device] of listed){
    const disconnected = waitingForDevice && id === deviceId
    const option = document.createElement('button')
    option.className = 'device-row'
    option.role = 'option'
    option.disabled = disconnected
    option.tabIndex = -1
    option.setAttribute('aria-selected',String(id === deviceId))
    const label = document.createElement('span')
    label.textContent = device.name
    const detail = document.createElement('small')
    const activeState = {
      live:'Mirroring', trust:'Trust required', developer:'Developer Mode required',
      connecting:'Connecting', prepare:'Preparing', busy:'Screen busy'
    }[state]
    const deviceState = id === deviceId && activeState || (paired.has(id) ? 'Trusted' : 'Unpaired')
    detail.textContent = [device.system,disconnected ? 'Disconnected' : 'USB · '+deviceState].join(' · ')
    label.append(detail)
    option.append(icon(device.icon),label)
    if(disconnected){
      const mark = document.createElement('span')
      mark.className = 'previous-device'
      mark.textContent = 'Previous'
      option.append(mark)
    } else if(id === deviceId){
      const mark = document.createElement('span')
      mark.className = 'checkmark'
      mark.setAttribute('aria-hidden','true')
      option.append(mark)
    }
    option.addEventListener('click',() => {
      const switching = active && deviceId !== id
      deviceId = id
      closePopup(true)
      if(switching) connect()
      else render(state)
    })
    list.append(option)
  }
  const preferred = list.querySelector('[aria-selected="true"]:enabled') ?? list.querySelector('button:enabled')
  if(preferred) preferred.tabIndex = 0
  const note = $('picker-note')
  note.hidden = !active
  note.textContent = waitingForDevice ? 'Choose another device to stop waiting and connect to it.' :
    'Selecting another device ends this session.'
  $('picker-count').textContent = attached.length ? attached.length+' USB devices' : 'No USB devices'
}

function selectTrustTopic(topic) {
  $('trust-pairing-steps').hidden = topic !== 'pairing'
  $('trust-more-copy').hidden = topic !== 'issues'
  for(const button of trustTopicButtons) button.setAttribute('aria-pressed',String(button.dataset.trustTopic === topic))
  $('usb-steps').scrollTop = 0
}

function render(next) {
  const entering = state !== next
  const previousFocus = document.activeElement
  state = next
  const live = state === 'live'
  viewerWindow.dataset.live = String(live)
  const picked = devices[deviceId]
  if(rotation === 180 && picked.type === 'iPhone') rotation = 0
  const active = sessionStates.includes(state)
  const empty = unlistedStates.includes(state)
  if(live) paired.add(deviceId)
  if(state === 'trust') paired.delete(deviceId)
  let presentation = help[state]
  if(live) presentation = ['Live over USB','',()=>'','live','']
  if(state === 'ready' && !paired.has(deviceId)){
    presentation = ['Unpaired','Set up this device',device => 'Unlock your '+device.type+' and select Connect to start pairing.','warn','Connect']
  }
  const [status,title,description,tone,action] = presentation
  $('sample-device').value = deviceId
  $('sample-state').value = live && $('brightness-button').dataset.status === 'failed' ? 'dim-failed' : state
  $('device-name').textContent = empty ? 'USB devices' : picked.name
  $('device-icon').textContent = empty ? 'usb' : picked.icon
  $('device-picker').setAttribute('aria-label','USB device: '+(empty ? 'none' : picked.name))
  $('device-picker').title = empty ? 'USB devices' : picked.name
  $('connection-strip').dataset.tone = tone
  $('connection-strip').dataset.state = state
  $('state-label').textContent = status
  $('announce').textContent = status
  const end = $('end-session')
  end.hidden = !live
  $('cancel-setup').hidden = !active || live
  $('stage').dataset.mode = live ? 'live' : 'setup'
  $('workarea').dataset.live = String(live)
  mirror.hidden = !live
  $('rail').hidden = !live
  $('live-tools').hidden = !live
  if(!live){
    displayShortcut()
    for(const id of ['stream','brightness']){
      if(!$(id).hidden) panel(id,false)
    }
  }
  commandStrip.hidden = !live
  const settingsAnchor = $('settings-anchor')
  const settingsParent = live ? $('live-tools') : $('cancel-setup').parentElement
  if(settingsAnchor.parentElement !== settingsParent){
    settingsParent.append(settingsAnchor)
    if(previousFocus === $('settings-button')) previousFocus.focus({preventScroll:true})
  }
  $('setup').hidden = live
  $('setup').dataset.state = state
  $('setup').dataset.tone = tone
  $('setup').dataset.device = picked.type.toLowerCase()
  if(!live) {
    const port = unlistedStates.includes(state) || state === 'reconnect' ? 'open' : 'seated'
    const model = unlistedStates.includes(state) ? 'iPhone' : picked.type
    $('usb-art').src = state === 'service' ? usbArt.service : usbArt[model][port]
  }
  $('setup-title').textContent = title
  $('setup-copy').textContent = description(picked)
  $('setup-copy').hidden = state === 'developer'
  $('ready-device').hidden = state !== 'ready'
  $('ready-device').textContent = [picked.system,paired.has(deviceId) ? 'Trusted' : 'Unpaired'].join(' · ')
  const waiting = {
    trust:['Waiting for Trust','If you declined the prompt, open Trust help to reset the permission.'],
    reconnect:['Waiting for the device','Try a different USB data cable or port.'],
    prepare:['Checking developer support',null],
    connecting:['Opening the USB session',null],
    discovering:['Scanning USB',null]
  }[state]
  $('setup-progress').hidden = !waiting
  $('setup-progress-label').textContent = waiting?.[0] ?? ''
  if(entering){
    clearInterval(setupTimer)
    $('setup-escalation').hidden = true
    $('setup').removeAttribute('data-delayed')
    if(waiting){
      const startedAt = performance.now()
      const elapsed = $('setup-elapsed')
      const updateElapsed = () => {
        const seconds = Math.floor((performance.now()-startedAt)/1000)
        const minutes = Math.floor(seconds/60)
        elapsed.textContent = minutes+':'+String(seconds%60).padStart(2,'0')
        elapsed.dateTime = 'PT'+seconds+'S'
        if(seconds >= 24 && waiting[1]){
          $('setup-escalation').textContent = waiting[1]
          $('setup-escalation').hidden = !$('usb-steps').hidden
          $('setup').setAttribute('data-delayed','')
        }
      }
      updateElapsed()
      setupTimer = setInterval(updateElapsed,1000)
    }
  }
  $('developer-list').hidden = state !== 'developer'
  $('developer-help').hidden = state !== 'developer'
  $('primary').hidden = !action || action === 'Cancel'
  $('primary').textContent = action ?? ''
  $('retry-trust').hidden = state !== 'trust'
  $('retry-trust').removeAttribute('aria-busy')
  $('show-error').hidden = state !== 'busy'
  $('show-error').textContent = 'Details'
  $('show-error').setAttribute('aria-expanded','false')
  $('error-message').hidden = true
  $('usb-help').hidden = !['absent','reconnect','trust','service'].includes(state)
  $('usb-help').textContent = ({trust:'Trust help',service:'Service steps'})[state] ?? 'Connection help'
  $('usb-help').setAttribute('aria-expanded','false')
  $('trust-help-topics').hidden = true
  $('usb-steps').hidden = true
  $('trust-guide').hidden = state !== 'trust'
  if(state === 'trust') selectTrustTopic('pairing')
  $('cable-guide').hidden = ['trust','service'].includes(state)
  $('service-steps').hidden = state !== 'service'
  $('setup-buttons').hidden = $('primary').hidden && $('usb-help').hidden
  const landscape = rotation%180 !== 0
  $('workarea').dataset.orientation = landscape && live ? 'landscape' : 'portrait'
  const width = landscape ? picked.height : picked.width
  const height = landscape ? picked.width : picked.height
  mirror.style.setProperty('--ratio',width/height)
  const pixelsPerPoint = picked.type === 'iPad' ? 2 : 3
  sampleSurface.style.setProperty('--device-width',width/pixelsPerPoint+'px')
  sampleSurface.style.setProperty('--device-height',height/pixelsPerPoint+'px')
  $('resolution').textContent = width+' × '+height
  const orientation = orientations[rotation/90]
  const caption = $('orientation-caption')
  caption.hidden = !live
  caption.toggleAttribute('data-landscape',landscape)
  $('orientation-full').textContent = orientation
  $('orientation-short').textContent = shortOrientations[rotation/90]
  const positions = picked.type === 'iPhone'
    ? 'Rotate cycles through portrait and both landscape positions.'
    : 'Rotate cycles through all four positions.'
  caption.title = orientation+'. '+positions
  caption.setAttribute('aria-description',positions)
  for(const [id,degrees] of rotationKeys){
    const key = $(id)
    const destination = orientations[nextRotation(degrees)/90].toLowerCase()
    key.dataset.hintLabel = 'To '+destination
    key.setAttribute('aria-description','Switch to '+destination)
  }
  for(const item of document.querySelectorAll('button[data-orientation]')){
    item.setAttribute('aria-pressed',String(item.dataset.orientation === (landscape ? 'landscape' : 'portrait')))
  }
  for(const zone of gestures) clearNavigationAck(zone)
  resetContact()
  resetZoom()
  fitRim()
  if(live && hintedKey) displayShortcut(hintedKey)

  const heading = $('setup-title')
  const primary = $('primary')
  const expired = viewerWindow.contains(previousFocus) &&
    (!previousFocus.getClientRects().length || previousFocus.matches(':disabled'))
  if(expired || (entering && previousFocus === heading)){
    const destination = live ? $('back') : !primary.hidden ? primary :
      ['connecting','prepare'].includes(state) ? $('cancel-setup') :
      state === 'trust' ? $('retry-trust') : heading
    destination.focus({preventScroll:true})
  }
}

function setState(next) {
  clearTimeout(connectTimer)
  clearTimeout(dimTimer)
  clearTimeout(scanTimer)
  clearTimeout(trustTimer)
  trustTimer = undefined
  scanTimer = undefined
  $('picker-scan').disabled = false
  closePopup()
  showDim()
  render(next)
}

function connect() {
  if(!paired.has(deviceId)){
    setState('trust')
    return
  }
  setState('connecting')
  connectTimer = setTimeout(() => {
    render('live')
    if(enabled('dim-on-connect')) requestDim()
  },matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 370)
}

function requestDim() {
  clearTimeout(dimTimer)
  showDim('pending')
  dimTimer = setTimeout(() => showDim('sent'),570)
}

function rescan() {
  if(scanTimer) return
  if(popup){
    $('picker-scan').disabled = true
    $('picker-count').textContent = 'Scanning USB…'
    scanTimer = setTimeout(() => {
      scanTimer = undefined
      $('picker-scan').disabled = false
      if(popup?.panel === $('picker')) updatePicker()
    },450)
    return
  }
  const before = state
  setState('discovering')
  scanTimer = setTimeout(() => {
    scanTimer = undefined
    render(before)
    if(popup?.panel === $('picker')) updatePicker()
  },450)
}

function openPopup(panel,button,focus) {
  const same = popup?.panel === panel
  closePopup()
  if(same) return
  panel.hidden = false
  button.setAttribute('aria-expanded','true')
  popup = {panel,button}
  alignPopup()
  focus?.focus({preventScroll:true})
}

function alignPopup() {
  if(!popup?.panel.matches('.control-panel')) return
  const {panel,button} = popup
  const windowBounds = viewerWindow.getBoundingClientRect()
  const anchor = button.getBoundingClientRect()
  const leftLimit = windowBounds.left+8
  const rightLimit = windowBounds.right-8
  panel.removeAttribute('data-in-deck')
  panel.removeAttribute('data-docked')
  panel.removeAttribute('data-narrow')
  panel.style.removeProperty('--panel-width')
  let width = panel.offsetWidth
  let left = Math.max(leftLimit,anchor.right-width)
  let restingFrame
  const setupSettings = mirror.hidden && panel.id === 'settings'
  const deckPanel = panel.id === 'stream' || panel.id === 'settings' && !setupSettings
  if(deckPanel){
    const toolsStart = $('stream-button').getBoundingClientRect().left
    const gap = toolsStart-$('rail').getBoundingClientRect().right
    const deckWidth = Math.min(264,Math.floor(gap)-10)
    if(deckWidth>=212){
      panel.setAttribute('data-in-deck','')
      panel.removeAttribute('data-anchored')
      panel.style.setProperty('--panel-width',deckWidth+'px')
      panel.style.setProperty('--panel-deck-offset',anchor.right-toolsStart+5+'px')
      stage.removeAttribute('data-panel-edge')
      return
    }
  }
  if(setupSettings){
    panel.setAttribute('data-docked','')
    width = Math.min(rightLimit-leftLimit,560)
    left = Math.max(leftLimit,anchor.right-width)
    panel.style.setProperty('--panel-width',width+'px')
  } else if(!mirror.hidden){
    workarea.removeAttribute('data-setup-panel')
    workarea.removeAttribute('data-setup-inset')
    const viewport = stage.getBoundingClientRect()
    const style = getComputedStyle(stage)
    const padding = name => parseFloat(style.getPropertyValue('--mirror-'+name))
    const ratio = parseFloat(mirror.style.getPropertyValue('--ratio'))
    const stageHeight = viewport.height-padding('top')-padding('bottom')
    const height = Math.min(stageHeight,(viewport.width-2*padding('side'))/ratio)
    const top = viewport.top+padding('top')+(stageHeight-height)/2
    restingFrame = {top,bottom:top+height}
    const mirrorEdge = viewport.left+(viewport.width+height*ratio)/2+10
    const sideWidth = Math.min(width,Math.floor(rightLimit-mirrorEdge))
    const sideLeft = Math.max(mirrorEdge,Math.min(rightLimit-sideWidth,anchor.right-sideWidth))
    if(sideWidth>=168 && sideLeft+20<=anchor.right){
      width = sideWidth
      left = sideLeft
      panel.toggleAttribute('data-narrow',sideWidth<180)
    } else {
      panel.setAttribute('data-docked','')
      const dockWidth = {settings:560,brightness:490,stream:450}[panel.id]
      width = Math.min(rightLimit-leftLimit,dockWidth)
      left = Math.max(leftLimit,anchor.right-width)
    }
    panel.style.setProperty('--panel-width',width+'px')
  }
  const notchStart = Math.max(left+20,anchor.left)
  const notchEnd = Math.min(left+width-20,anchor.right)
  const anchorCenter = anchor.left+anchor.width/2
  const notch = Math.max(notchStart,Math.min(notchEnd,anchorCenter))
  panel.style.setProperty('--panel-shift',left+width-anchor.right+'px')
  panel.toggleAttribute('data-anchored',notchStart<=notchEnd)
  panel.style.setProperty('--panel-notch',notch-left+'px')

  if(setupSettings){
    reserveSetupSpace(panel)
    return
  }
  if(!panel.hasAttribute('data-docked')){
    stage.removeAttribute('data-panel-edge')
    return
  }
  const area = stage.getBoundingClientRect()
  const bounds = panel.getBoundingClientRect()
  const above = !deckPanel
  const clearance = panel.id === 'stream' ? 12 : 8
  const collision = above ? bounds.bottom+clearance > restingFrame.top :
    bounds.top-clearance < restingFrame.bottom
  if(collision){
    const inset = above ? bounds.bottom-area.top+clearance : area.bottom-bounds.top+clearance
    stage.style.setProperty('--panel-inset',Math.ceil(inset)+'px')
    stage.dataset.panelEdge = above ? 'top' : 'bottom'
  } else stage.removeAttribute('data-panel-edge')
}

function reserveSetupSpace(panel) {
  const panelBounds = panel.getBoundingClientRect()
  const recovery = $('usb-steps')
  const stageScroll = stage.scrollTop
  const recoveryScroll = recovery.scrollTop
  workarea.style.setProperty('--setup-inset','0px')
  workarea.removeAttribute('data-setup-inset')
  workarea.setAttribute('data-setup-panel','')
  const setupItems = stage.querySelectorAll('.connector-art,#setup-title,#setup-copy,#setup-progress,#setup-buttons,#ready-device,#developer-list,#trust-help-topics,#usb-steps,#error-message')
  const needsSpace = Array.from(setupItems).some(item => {
    const bounds = item.getBoundingClientRect()
    return bounds.height>0 && bounds.left<panelBounds.right && bounds.right>panelBounds.left &&
      bounds.top<panelBounds.bottom+8 && bounds.bottom>panelBounds.top
  })
  if(needsSpace){
    const inset = panelBounds.bottom-workarea.getBoundingClientRect().top+8
    workarea.style.setProperty('--setup-inset',Math.ceil(inset)+'px')
    workarea.setAttribute('data-setup-inset','')
  }
  stage.scrollTop = stageScroll
  recovery.scrollTop = recoveryScroll
}

function closePopup(restore = false) {
  if(!popup) return
  const {panel,button} = popup
  panel.hidden = true
  button.setAttribute('aria-expanded','false')
  popup = undefined
  stage.removeAttribute('data-panel-edge')
  workarea.removeAttribute('data-setup-panel')
  workarea.removeAttribute('data-setup-inset')
  if(restore && !button.disabled) button.focus({preventScroll:true})
  clearExpiredDim()
}

function panel(id,open,focus = false) {
  if(!open){
    if(popup?.panel.id === id) closePopup(focus)
    return
  }
  resetContact()
  openPopup($(id),$(id+'-button'),focus ? $(panelFocus[id]) : undefined)
}

const enabled = id => $(id).getAttribute('aria-checked') === 'true'
for(const id of ['wheel-zoom','dim-on-connect']){
  $(id).addEventListener('click',event => {
    const on = !enabled(id)
    event.currentTarget.setAttribute('aria-checked',String(on))
  })
}
$('settings-button').addEventListener('click',() => {
  panel('settings',$('settings').hidden,true)
})
$('device-picker').addEventListener('click',event => {
  const same = popup?.panel === $('picker')
  if(same){ closePopup(true); return }
  updatePicker()
  const options = $('device-options')
  const firstSelectable = options.querySelector('[tabindex="0"]') ?? $('picker-scan')
  openPopup($('picker'),event.currentTarget,firstSelectable)
})
$('stream-button').addEventListener('click',() => {
  panel('stream',$('stream').hidden,true)
})
$('brightness-button').addEventListener('click',() => {
  panel('brightness',$('brightness').hidden,true)
})
$('brightness-button').addEventListener('blur',clearExpiredDim)
$('retry-dim').addEventListener('click',() => {
  if(state !== 'live' || $('retry-dim').hidden) return
  $('brightness').focus({preventScroll:true})
  requestDim()
})
$('picker-scan').addEventListener('click',rescan)
$('device-options').addEventListener('keydown',event => {
  if(!['ArrowDown','ArrowUp','Home','End'].includes(event.key)) return
  const options = [...event.currentTarget.querySelectorAll('button:not(:disabled)')]
  if(!options.length) return
  const index = options.indexOf(document.activeElement)
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? options.length - 1 : index+(event.key === 'ArrowDown' ? 1 : -1)
  event.preventDefault()
  const destination = options[(next+options.length)%options.length]
  for(const option of options) option.tabIndex = option === destination ? 0 : -1
  destination.focus()
})
document.addEventListener('focusin',event => {
  if(workarea.hasAttribute('data-setup-panel') && stage.contains(event.target)) return
  if(popup && event.target !== popup.button && !popup.panel.contains(event.target)) closePopup()
})
document.addEventListener('pointerdown',event => {
  blockedClick = false
  if(!popup || popup.panel.contains(event.target) || popup.button.contains(event.target)) return
  if(workarea.hasAttribute('data-setup-panel') && stage.contains(event.target)) return
  const action = event.target.closest('button,a,input,select,summary,[tabindex]')
  const deviceControl = !mirror.hidden && (stage.contains(event.target) || event.target.closest('#rail,#end-session'))
  blockedClick = Boolean(deviceControl) || !action
  if(blockedClick){
    event.preventDefault()
    event.stopPropagation()
  }
  closePopup(blockedClick)
},true)
document.addEventListener('click',event => {
  if(blockedClick && event.detail > 0){
    blockedClick = false
    event.preventDefault()
    event.stopPropagation()
  }
},true)
document.addEventListener('wheel',event => {
  if(!popup || mirror.hidden || !stage.contains(event.target)) return
  closePopup(true)
  event.preventDefault()
  event.stopPropagation()
},{capture:true,passive:false})
document.addEventListener('keydown',event => {
  if(event.key === 'Escape'){
    if(contact){
      if(contact.zone) acknowledgeNavigation(contact.zone,'Cancelled')
      else resetContact()
      return
    }
    if(popup){
      const focused = document.activeElement
      closePopup(popup.panel.contains(focused) || focused === document.body)
      return
    }
  }
  if(!event.ctrlKey || event.altKey || event.metaKey || event.repeat) return
  const shortcuts = {b:'back',h:'home',ArrowLeft:'rotate-left',ArrowRight:'rotate-right',d:state === 'live' ? 'end-session' : 'cancel-setup'}
  const key = event.key.length === 1 ? event.key.toLowerCase() : event.key
  const target = event.shiftKey ? shortcuts[key] : key === ',' ? 'settings-button' : undefined
  if(!target || !$(target).getClientRects().length) return
  event.preventDefault()
  if(target !== 'settings-button') closePopup(true)
  if(key === 'd') $(target).focus({preventScroll:true})
  $(target).click()
})

for(const button of document.querySelectorAll('button[data-orientation]')){
  button.addEventListener('click',() => {
    rotation = button.dataset.orientation === 'landscape' ? 90 : 0
    if(state === 'live') render('live')
    else setState('live')
  })
}
$('sample-device').addEventListener('change',event => { deviceId = event.target.value; closePopup(); render(state) })
$('sample-state').addEventListener('change',event => {
  if(event.target.value === 'trusted'){
    paired.add(deviceId)
    connect()
  } else if(event.target.value === 'dim-failed'){
    setState('live')
    showDim('failed')
  } else setState(event.target.value)
})
$('end-session').addEventListener('click',() => setState('ready'))
$('cancel-setup').addEventListener('click',() => setState('ready'))
$('primary').addEventListener('click',() => {
  if(unlistedStates.includes(state)) rescan()
  else connect()
})
$('retry-trust').addEventListener('click',event => {
  if(trustTimer) return
  const button = event.currentTarget
  const progress = $('setup-progress-label')
  const requestedDevice = deviceId
  button.setAttribute('aria-busy','true')
  progress.textContent = 'Rechecking Trust'
  trustTimer = setTimeout(() => {
    trustTimer = undefined
    button.removeAttribute('aria-busy')
    if(state !== 'trust' || requestedDevice !== deviceId) return
    if(paired.has(deviceId)) connect()
    else progress.textContent = 'Trust still pending'
  },650)
})
$('usb-help').addEventListener('click',event => {
  const help = $('usb-steps')
  help.hidden = !help.hidden
  $('trust-help-topics').hidden = help.hidden || state !== 'trust'
  event.currentTarget.setAttribute('aria-expanded',String(!help.hidden))
  if($('setup').hasAttribute('data-delayed')) $('setup-escalation').hidden = !help.hidden
})
for(const button of trustTopicButtons){
  button.addEventListener('click',() => selectTrustTopic(button.dataset.trustTopic))
}
const recoverySteps = $('usb-steps')
function updateRecoveryEdges() {
  const remaining = recoverySteps.scrollHeight-recoverySteps.clientHeight-recoverySteps.scrollTop
  recoverySteps.toggleAttribute('data-scroll-before',recoverySteps.scrollTop>4)
  recoverySteps.toggleAttribute('data-scroll-after',remaining>4)
}
const recoveryLayout = new ResizeObserver(updateRecoveryEdges)
recoveryLayout.observe(recoverySteps)
for(const id of ['trust-guide','cable-guide','service-steps']) recoveryLayout.observe($(id))
recoverySteps.addEventListener('scroll',updateRecoveryEdges,{passive:true})

let copyAttempt = 0
let copyTimer, lastCopy
function resetCopyFeedback() {
  clearTimeout(copyTimer)
  if(lastCopy) lastCopy.textContent = 'Copy'
  lastCopy = undefined
}
for(const button of document.querySelectorAll('[data-copy-command]')){
  button.addEventListener('click',async () => {
    const command = $(button.dataset.copyCommand)
    const attempt = ++copyAttempt
    resetCopyFeedback()
    let copied = false
    try {
      await navigator.clipboard.writeText(command.textContent)
      copied = true
    } catch {
      // In viewers without clipboard access, leave the command selected for manual copying.
    }
    if(attempt !== copyAttempt || !button.getClientRects().length) return
    if(!copied){
      const range = document.createRange()
      range.selectNodeContents(command)
      const selection = window.getSelection()
      selection.removeAllRanges()
      selection.addRange(range)
    }
    button.textContent = copied ? 'Copied' : 'Selected'
    $('announce').textContent = copied ? 'Command copied.' : 'Command selected. Use Ctrl+C to copy it.'
    lastCopy = button
    copyTimer = setTimeout(resetCopyFeedback,1800)
  })
}
$('show-error').addEventListener('click',event => {
  const details = $('error-message')
  details.hidden = !details.hidden
  event.currentTarget.setAttribute('aria-expanded',String(!details.hidden))
  event.currentTarget.textContent = details.hidden ? 'Details' : 'Hide details'
})
function nextRotation(degrees) {
  const step = (rotation+degrees+360)%360
  return step === 180 && devices[deviceId].type === 'iPhone' ? step+degrees : step
}
for(const [id,degrees] of rotationKeys){
  $(id).addEventListener('click',() => {
    rotation = nextRotation(degrees)
    closePopup()
    render('live')
  })
}
const shortcutHint = $('shortcut-hint')
const deskShortcut = '.rail [data-shortcut]'
let hintedKey

function placeShortcut() {
  if(!hintedKey || shortcutHint.hidden) return
  const bounds = viewerWindow.getBoundingClientRect()
  const region = hintedKey.closest('.rotate-section,.navigation-keys')
  const desk = region.getBoundingClientRect()
  const key = hintedKey.getBoundingClientRect()
  const {width,height} = shortcutHint.getBoundingClientRect()
  const ideal = key.x+(key.width-width)/2
  const margin = region.matches('.navigation-keys') ? 6 : 0
  shortcutHint.style.left = Math.max(desk.x+margin,Math.min(desk.right-width-margin,ideal))-bounds.x+'px'
  shortcutHint.style.top = commandStrip.getBoundingClientRect().top-height-2-bounds.y+'px'
}

function displayShortcut(key) {
  hintedKey = key
  shortcutHint.hidden = !key || !key.getClientRects().length ||
    gestures.some(zone => zone.matches('[data-dragging],[data-sent],[data-cancelled]'))
  if(shortcutHint.hidden) return
  const label = key.dataset.hintLabel ?? key.getAttribute('aria-label')
  shortcutHint.textContent = label+' · '+key.dataset.shortcut.replaceAll(' + ','+')
  placeShortcut()
}
for(const button of document.querySelectorAll(deskShortcut)){
  button.addEventListener('pointerenter',() => displayShortcut(button))
  button.addEventListener('pointerleave',() => displayShortcut(document.querySelector(deskShortcut+':focus-visible')))
  button.addEventListener('focus',() => {
    if(button.matches(':focus-visible')) displayShortcut(button)
  })
  button.addEventListener('blur',() => displayShortcut(document.querySelector(deskShortcut+':hover')))
}
for(const button of document.querySelectorAll('.titlebar [data-shortcut]')){
  button.title = button.getAttribute('aria-label')+' ('+button.dataset.shortcut+')'
}
$('photo-library').addEventListener('click',() => showPhoto('library'))
$('open-library').addEventListener('click',() => showPhoto('library'))
$('open-lake').addEventListener('click',() => showPhoto('lake'))
$('photo-save').addEventListener('click',event => {
  const pressed = event.currentTarget.getAttribute('aria-pressed') === 'false'
  event.currentTarget.setAttribute('aria-pressed',String(pressed))
  event.currentTarget.textContent = pressed ? 'Saved' : 'Save'
})
for(const button of document.querySelectorAll('[data-photo]')){
  button.addEventListener('click',() => showPhoto(button.dataset.photo))
}

function restingHint(zone) {
  return zone.dataset.gesture === 'home' ? 'Drag up' : 'Drag right'
}
function clearNavigationAck(zone) {
  clearTimeout(shortcutAcks.get(zone))
  shortcutAcks.delete(zone)
  zone.removeAttribute('data-sent')
  zone.removeAttribute('data-cancelled')
  zone.style.removeProperty('--grip-progress')
  zone.querySelector('small').textContent = restingHint(zone)
}
function acknowledgeNavigation(zone,outcome) {
  resetContact()
  clearNavigationAck(zone)
  zone.toggleAttribute('data-sent',outcome === 'Sent')
  zone.toggleAttribute('data-cancelled',outcome === 'Cancelled')
  zone.querySelector('small').textContent = outcome
  shortcutAcks.set(zone,setTimeout(() => clearNavigationAck(zone),1500))
  $('announce').textContent = zone.getAttribute('aria-label')+' '+outcome.toLowerCase()+'.'
  displayShortcut()
}
function sendNavigation(command) {
  const zone = gestures.find(track => track.dataset.gesture === command)
  acknowledgeNavigation(zone,'Sent')
  if(command === 'home') showPhoto('home')
  if(command === 'back' && sampleView === 'photo') showPhoto('library')
}
function resetContact() {
  contact = undefined
  $('drag-mark').hidden = true
  for(const zone of gestures){
    zone.removeAttribute('data-dragging')
    zone.removeAttribute('data-armed')
    zone.removeAttribute('data-align')
    zone.style.removeProperty('--grip-progress')
    if(!zone.matches('[data-sent],[data-cancelled]')) zone.querySelector('small').textContent = restingHint(zone)
  }
}

function trackContact(event) {
  if(contact?.pointerId !== event.pointerId) return
  const zone = contact.zone
  if(!zone){
    const bounds = mirror.getBoundingClientRect()
    const point = $('drag-mark')
    point.style.left = Math.max(0,Math.min(bounds.width,event.clientX-bounds.x))+'px'
    point.style.top = Math.max(0,Math.min(bounds.height,event.clientY-bounds.y))+'px'
    return
  }
  const dx = event.clientX-contact.x
  const dy = event.clientY-contact.y
  contact.dragged ||= Math.hypot(dx,dy)>tapTolerance
  if(!contact.dragged) return

  const isHome = zone.dataset.gesture === 'home'
  const forward = isHome ? -dy : dx
  const drift = Math.abs(isHome ? dx : dy)
  const straight = drift <= Math.max(12,forward*2/3)
  const progress = straight ? Math.max(0,Math.min(1,forward/gripTravel)) : 0
  const armed = progress === 1
  zone.style.setProperty('--grip-progress',progress)
  zone.toggleAttribute('data-armed',armed)
  zone.toggleAttribute('data-align',!straight)
  zone.querySelector('small').textContent = armed ? 'Release' :
    !straight ? 'Align' : progress > 0 ? 'Pull' : restingHint(zone)
}

function beginContact(event) {
  if(event.button !== 0 || contact) return
  const zone = event.target.closest('[data-gesture]')
  const button = event.target.closest('button')
  contact = {pointerId:event.pointerId,x:event.clientX,y:event.clientY,zone,dragged:false}
  const target = button || mirror
  target.setPointerCapture(event.pointerId)
  if(zone) {
    displayShortcut()
    clearNavigationAck(zone)
    zone.setAttribute('data-dragging','')
  } else {
    if(!button) event.preventDefault()
    $('drag-mark').hidden = false
  }
  trackContact(event)
}
function finishContact(event) {
  if(contact?.pointerId !== event.pointerId) return
  const {zone} = contact
  if(event.type === 'pointerup'){
    trackContact(event)
    if(zone){
      const bounds = zone.getBoundingClientRect()
      const within = event.clientX >= bounds.left && event.clientX < bounds.right &&
        event.clientY >= bounds.top && event.clientY < bounds.bottom
      if(zone.hasAttribute('data-armed') || (!contact.dragged && within)){
        sendNavigation(zone.dataset.gesture)
        return
      }
    }
  }
  if(zone) acknowledgeNavigation(zone,'Cancelled')
  else resetContact()
}
for(const target of [mirror,...gestures]){
  target.addEventListener('pointerdown',beginContact)
  target.addEventListener('pointermove',trackContact)
  for(const type of ['pointerup','pointercancel','lostpointercapture']){
    target.addEventListener(type,finishContact)
  }
}
for(const zone of gestures){
  zone.addEventListener('click',event => {
    // Pointer activation was already handled on release. Keep keyboard activation native.
    if(event.detail === 0) sendNavigation(zone.dataset.gesture)
  })
}
window.addEventListener('blur',resetContact)
function clearPinch() {
  clearTimeout(pinchTimer)
  $('pinch').hidden = true
}
function resetZoom() {
  zoom = 1
  pan = {x:0,y:0}
  $('photo').style.removeProperty('transform')
  clearPinch()
}
function applyZoom() {
  pan.x = Math.min(0,Math.max(sampleSurface.clientWidth*(1-zoom),pan.x))
  pan.y = Math.min(0,Math.max(sampleSurface.clientHeight*(1-zoom),pan.y))
  $('photo').style.transform = 'translate('+pan.x+'px,'+pan.y+'px) scale('+zoom+')'
}
$('sample').addEventListener('wheel',event => {
  if(!enabled('wheel-zoom') || !event.deltaY) return
  event.preventDefault()
  const bounds = event.currentTarget.getBoundingClientRect()
  const x = event.clientX-bounds.x
  const y = event.clientY-bounds.y
  if(sampleView === 'photo'){
    const before = zoom
    zoom = Math.max(1,Math.min(3,zoom*Math.exp(-event.deltaY*.0015)))
    const anchorX = x/displayScale
    const anchorY = y/displayScale
    pan = {x:anchorX-(anchorX-pan.x)*zoom/before,y:anchorY-(anchorY-pan.y)*zoom/before}
    applyZoom()
  }
  const marker = $('pinch')
  const span = event.deltaY < 0 ? 41 : 25
  clearPinch()
  marker.style.width = span+'px'
  marker.dataset.direction = event.deltaY < 0 ? 'Pinch out' : 'Pinch in'
  marker.style.left = Math.max(span/2,Math.min(bounds.width-span/2,x))+'px'
  marker.style.top = Math.max(8,Math.min(bounds.height-8,y))+'px'
  marker.hidden = false
  pinchTimer = setTimeout(clearPinch,650)
},{passive:false})

if(query.has('compact')) document.querySelector('.window').style.setProperty('--window-height','440px')
render(Object.hasOwn(help,query.get('state')) ? query.get('state') : 'live')
if(query.get('panel') === 'settings') panel('settings',true)
if(query.get('panel') === 'picker' && !$('device-picker').disabled) $('device-picker').click()
if(query.get('panel') === 'stream' && state === 'live') $('stream-button').click()
if(query.get('dim') && state === 'live'){
  showDim(query.get('dim'))
  if(query.get('panel') === 'brightness') panel('brightness',true)
}
