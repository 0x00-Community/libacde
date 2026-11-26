# usage: python3 packets.py <media file> <stream index> <codec string> <out.json>: the stream's packets (decode order) and
# its decoder config description, for the codec tests (libacde-next #15)
import json, subprocess, sys
src, index, codec, out = sys.argv[1:5]
probe = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-select_streams', index, '-show_packets', '-show_data', '-show_streams', '-show_entries', 'stream=extradata,width,height,time_base,sample_rate,channels:packet=pts,duration,flags,data,size', '-show_data', '-of', 'json', src]))
stream = probe['streams'][0]
def hexdump(text):
    out = bytearray()
    for line in (text or '').splitlines():
        body = line.split(':', 1)[1] if ':' in line else ''
        body = body[:41]
        out += bytes.fromhex(body.replace(' ', ''))
    return out.hex()
num, den = map(int, stream['time_base'].split('/'))
packets = [{'timestamp': round(int(p['pts']) * 1_000_000 * num / den), 'duration': round(int(p.get('duration', 0)) * 1_000_000 * num / den), 'key': 'K' in p['flags'], 'data': hexdump(p['data'])} for p in probe['packets']]
for p, raw in zip(packets, probe['packets']):
    assert len(p['data']) // 2 == int(raw['size']), (len(p['data']) // 2, raw['size'])
json.dump({'source': src.split('/')[-1], 'codec': codec, 'width': stream.get('width'), 'height': stream.get('height'), 'sampleRate': int(stream['sample_rate']) if 'sample_rate' in stream else None, 'channels': stream.get('channels'), 'description': hexdump(stream.get('extradata')), 'packets': packets}, open(out, 'w'), indent=1)
print(out, len(packets), 'packets')
