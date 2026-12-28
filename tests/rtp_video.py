"""Serve H.264 over RTP/UDP and RTSP interleaved TCP on the loopback interface."""
import base64
import re
import socket
import struct
import subprocess
import threading
import time


def check(root, run, env):
    run("ffmpeg","-loglevel","error","-f","lavfi","-i","testsrc2=s=160x120:d=0.24:r=25",
        "-c:v","libx264","-bf","0","-g","25","-f","h264","video.h264")
    file=root/"video.h264"
    units=[v for v in re.split(b"\x00\x00\x00?\x01",file.read_bytes()) if v]
    sets=[v for v in units if v[0]&31 in [7,8]]
    frames=[v for v in units if v[0]&31 in [1,5]]
    assert len(frames)==6 and len(sets)==2
    params=",".join(base64.b64encode(v).decode() for v in sets)
    def packets(send, inband):
        seq=65529
        def packet(data,i,last):
            nonlocal seq
            send(struct.pack(">BBHII",128,96+128*last,seq&65535,(0xfffffff0+3600*i)&0xffffffff,19)+data)
            seq+=1
        if inband:
            packet(b"\x78"+b"".join(struct.pack(">H",len(s))+s for s in sets),0,False)
        # Lose an IDR fragment, then supply a complete new IDR.
        packet(bytes([124,133])+frames[0][1:32],0,False)
        seq+=1
        packet(bytes([124,69])+frames[0][50:80],0,True)
        for i,v in enumerate(frames):
            if i==1:
                packet(v,i+1,True)
            else:
                for p in range(1,len(v),400):
                    end=p+400>=len(v)
                    flags=(128 if p==1 else 0)+(64 if end else 0)
                    if flags==192:
                        packet(v,i+1,True)
                    else:
                        packet(bytes([(v[0]&224)|28,(v[0]&31)|flags])+v[p:p+400],i+1,end)
            time.sleep(.025)

    def test(url):
        subprocess.run(["cargo","test","--locked","--bin","bear-player","video_rtp","--","--ignored"],
                       env=dict(env,BEAR_RTP=url,BEAR_EXPECT=str(file)),check=True,timeout=35)
    with socket.socket() as server:
        server.bind(("127.0.0.1",0))
        server.listen(1)
        server.settimeout(12)
        def rtsp():
            with server.accept()[0] as conn:
                conn.settimeout(10)
                for seq in range(1,4):
                    request=b""
                    while not request.endswith(b"\r\n\r\n"):
                        data=conn.recv(2048)
                        assert data
                        request+=data
                    sdp=("v=0\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n"
                         f"a=fmtp:96 packetization-mode=1;sprop-parameter-sets={params}\r\na=control:video\r\n") if seq==1 else ""
                    headers="Session: sample\r\nTransport: RTP/AVP/TCP;interleaved=0-1\r\n" if seq==2 else ""
                    conn.sendall(f"RTSP/1.0 200 OK\r\nCSeq: {seq}\r\n{headers}Content-Length: {len(sdp)}\r\n\r\n{sdp}".encode())
                packets(lambda v:conn.sendall(b"$\0"+struct.pack(">H",len(v))+v),False)
        thread=threading.Thread(target=rtsp,daemon=True)
        thread.start()
        test(f"rtsp://127.0.0.1:{server.getsockname()[1]}/video")
        thread.join()
    with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as probe:
        probe.bind(("127.0.0.1",0))
        dest=probe.getsockname()
    stop=threading.Event()
    def udp():
        with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as sock:
            while not stop.wait(.2):
                # Swap two fragments in the complete IDR across sequence wrap.
                held = None
                def send(v):
                    nonlocal held
                    if v[2:4] == b"\xff\xff":
                        held = v
                        return
                    sock.sendto(v,dest)
                    if held is not None:
                        sock.sendto(held,dest)
                        held = None
                packets(send,True)
    thread=threading.Thread(target=udp,daemon=True)
    thread.start()
    try:
        test(f"rtp://127.0.0.1:{dest[1]}?h264=96")
    finally:
        stop.set()
        thread.join()
