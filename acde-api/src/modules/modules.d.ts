declare module 'acde:fs' {
  const fs: import('../types/modules').AcdeModules['fs']
  export { fs, fs as default }
}
declare module 'acde:office' {
  const office: import('../types/modules').AcdeModules['office']
  export { office, office as default }
}
declare module 'acde:terminal' {
  const terminal: import('../types/modules').AcdeModules['terminal']
  export { terminal, terminal as default }
}
declare module 'acde:power' {
  const power: import('../types/modules').AcdeModules['power']
  export { power, power as default }
}
declare module 'acde:input' {
  const input: import('../types/modules').AcdeModules['input']
  export { input, input as default }
}
declare module 'acde:display' {
  const display: import('../types/modules').AcdeModules['display']
  export { display, display as default }
}

declare module 'acde:devices' {
  const devices: import('../types/modules').AcdeModules['devices']
  export { devices, devices as default }
}

declare module 'acde:audio' {
  const audio: import('../types/modules').AcdeModules['audio']
  export { audio, audio as default }
}

declare module 'acde:bluetooth' {
  const bluetooth: import('../types/modules').AcdeModules['bluetooth']
  export { bluetooth, bluetooth as default }
}

declare module 'acde:system' {
  const system: import('../types/modules').AcdeModules['system']
  export { system, system as default }
}

declare module 'acde:processes' {
  const processes: import('../types/page').AcdeProcesses
  export { processes, processes as default }
}

declare module 'acde:network' {
  const network: import('../types/modules').AcdeModules['network']
  export { network, network as default }
}
declare module 'acde:windows' {
  const windows: import('../types/modules').AcdeModules['windows']
  export { windows, windows as default }
}
declare module 'acde:launch' {
  const launch: import('../types/modules').AcdeModules['launch']
  export { launch, launch as default }
}
declare module 'acde:packages' {
  const packages: import('../types/modules').AcdeModules['packages']
  export { packages, packages as default }
}
declare module 'acde:apps' {
  const apps: import('../types/modules').AcdeModules['apps']
  export { apps, apps as default }
}
declare module 'acde:desktop' {
  const desktop: import('../types/modules').AcdeModules['desktop']
  export { desktop, desktop as default }
}
declare module 'acde:desktops' {
  const desktops: import('../types/modules').AcdeModules['desktops']
  export { desktops, desktops as default }
}
declare module 'acde:session' {
  const session: import('../types/modules').AcdeModules['session']
  export { session, session as default }
}
declare module 'acde:inspect' {
  const inspect: import('../types/modules').AcdeModules['inspect']
  export { inspect, inspect as default }
}
declare module 'acde:open' {
  const open: import('../types/modules').AcdeModules['open']
  export { open, open as default }
}
declare module 'acde:openPath' {
  const openPath: import('../types/modules').AcdeModules['openPath']
  export { openPath, openPath as default }
}
declare module 'acde:handlers' {
  const handlers: import('../types/modules').AcdeModules['handlers']
  export { handlers, handlers as default }
}
declare module 'acde:permissions' {
  const permissions: import('../types/modules').AcdeModules['permissions']
  export { permissions, permissions as default }
}
declare module 'acde:setDefault' {
  const setDefault: import('../types/modules').AcdeModules['setDefault']
  export { setDefault, setDefault as default }
}
declare module 'acde:software' {
  const software: import('../types/modules').AcdeModules['software']
  export { software, software as default }
}
declare module 'acde:ime' {
  const ime: import('../types/modules').AcdeModules['ime']
  export { ime, ime as default }
}
declare module 'acde:window' {
  const self: import('../types/modules').AcdeModules['window']
  export { self as window, self as default }
}
declare module 'acde:world' {
  const world: import('../types/page').AcdeWorld
  export { world, world as default }
}
declare module 'acde:actions' {
  const actions: import('../types/modules').AcdeModules['actions']
  export { actions, actions as default }
}
declare module 'acde:capabilities' {
  const capabilities: import('../types/modules').AcdeModules['capabilities']
  export { capabilities, capabilities as default }
}
declare module 'acde:services' {
  const services: import('../types/modules').AcdeModules['services']
  export { services, services as default }
}
declare module 'acde:lock' {
  const lock: import('../types/modules').AcdeModules['lock']
  export { lock, lock as default }
}
declare module 'acde:icons' {
  const icons: import('../types/modules').AcdeModules['icons']
  export { icons, icons as default }
}
declare module 'acde:sounds' {
  const sounds: import('../types/modules').AcdeModules['sounds']
  export { sounds, sounds as default }
}
declare module 'acde:*' {
  const service: unknown
  export default service
}
