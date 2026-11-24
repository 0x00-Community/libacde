const native = globalThis.acde_native;
const results = {};

const settle = async (name, run) => {
    try {
        const value = await run();
        results[name] = { ok: true, value: value === undefined ? '<undefined>' : value };
    } catch (e) {
        results[name] = { ok: false, error: String(e?.message ?? e), code: e?.code ?? null };
    }
    return results[name].ok;
};

const shape = (value) => (value && typeof value === 'object' ? Object.keys(value).sort() : typeof value);

const files = async () => {
    const finder = new native.Finder();
    await settle('Finder.locate', async () => shape(await finder.locate('/')));
    await settle('Finder.admit', () => finder.admit('/etc/hostname', ['/nonexistent-root'], 'napi.check'));
    await settle('Finder.locate(42)', () => finder.locate(42));
    await settle('Finder.call', () => native.Finder.call({ probe: true }));
};

const login = async () => {
    await settle('Greetd.available', () => native.Greetd.available());
    const user = (u) => typeof u.name === 'string' && typeof u.fullName === 'string' && typeof u.uid === 'number';
    await settle('Greetd.users', async () => (await native.Greetd.users()).every(user));
    await settle('Greetd.login', () => native.Greetd.login('nobody', 'secret', ['true'], []));
};

const devtools = async () => {
    await settle('DevTools.open', () => native.DevTools.open());
    await settle('DevTools.targets', () => native.DevTools.targets([{ id: 'w', kind: 'page', title: 't', url: 'acde://w' }]));
    await settle('DevTools.reloading', () => native.DevTools.reloading('w'));
};

const bus = async () => {
    const requests = [];
    let desktop = null;
    const opened = await settle('DesktopBus.open', () => {
        desktop = native.DesktopBus.open((request) => {
            requests.push(request);
            return null;
        });
        return desktop.names;
    });
    await settle('DesktopBus.send', () => native.DesktopBus.send(['file:///tmp/napi-check'], 'napi.check'));
    if (opened) {
        results['DesktopBus.handled'] = requests;
        desktop.close();
    }
    let appearance = null;
    const opening = async () => {
        appearance = await native.Appearance.open();
        return shape(appearance);
    };
    if (await settle('Appearance.open', opening)) {
        await settle('Appearance.dark', () => appearance.dark());
    }
    await settle('Accessibility.open', async () => shape(await native.Accessibility.open()));
};

const run = async () => {
    results.exports = Object.keys(native).filter((k) => k !== 'Shell').sort();
    results.kinds = Object.fromEntries(results.exports.map((k) => [k, typeof native[k]]));
    await files();
    await login();
    await devtools();
    await settle('Voice.stop', () => new native.Voice().stop(7));
    await bus();
    return results;
};

run()
    .then(
        (r) => JSON.stringify(r),
        (e) => JSON.stringify({ failed: String(e?.stack ?? e) }),
    )
    .then((text) => {
        globalThis.results = text;
    });
