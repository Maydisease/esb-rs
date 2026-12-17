mod common;
use esbuild_cmd::*;
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};

struct Chunks<'a>(&'a [u8], usize);
impl Read for Chunks<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        assert_eq!(buf.len(), 16384);
        let limit = self.1.min(buf.len());
        self.0.read(&mut buf[..limit])
    }
}

fn unknown(id: u32, name: &[u8]) -> Vec<u8> {
    encode_packet(&Packet {
        id,
        is_request: true,
        value: PacketValue::Map([(b"command".to_vec(), PacketValue::String(name.to_vec()))].into()),
    })
}

#[test]
fn stream_fragments_and_packet_boundaries() {
    let mut input = unknown(0, b"");
    input.extend(unknown(1, b"ping"));
    input.extend(unknown(2, b"serve-stop"));
    for (id, n) in [(3, 16383), (4, 16384), (5, 16385), (0x7fff_ffff, 65536)] {
        let mut name = vec![0xff; n - unknown(id, b"").len()];
        name[0] = 0;
        input.extend(unknown(id, &name));
    }
    input.extend([3, 0, 0, 0, 1, 2, 3]); // Missing packet ID, ignored.
    input.extend([255; 4]); // Incomplete final packet.
    let mut child = Command::new(common::go_binary())
        .arg("--service=0.28.2")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let expected = std::thread::scope(|scope| {
        let bytes = &input;
        scope.spawn(move || pipe.write_all(bytes).unwrap());
        child.wait_with_output().unwrap()
    });
    assert!(expected.status.success());
    for chunk in [1, 3, 4, 5, 16383, 16384, 16385] {
        let mut actual = Vec::new();
        run_service_with_io(false, Chunks(&input, chunk), &mut actual).unwrap();
        assert_eq!(actual.len(), expected.stdout.len());
        assert!(actual == expected.stdout, "framing mismatch with {chunk}-byte reads");
    }
}

#[test]
fn version_and_io_errors() {
    let mut output = vec![];
    run_service_with_io(true, io::empty(), &mut output).unwrap();
    assert_eq!(output, b"\x06\0\0\x000.28.2");
    for capacity in [0, output.len() - 1, output.len(), output.len() + 1] {
        let mut buf = vec![0; capacity];
        let input = unknown(0, b"?");
        let err = run_service_with_io(false, input.as_slice(), buf.as_mut_slice()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WriteZero);
    }
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    assert_eq!(run_service_with_io(false, Broken, io::sink()).unwrap_err().kind(), io::ErrorKind::BrokenPipe);
}

#[test]
fn invalid_packets_do_not_strand_the_writer() {
    let unexpected_reply = encode_packet(&Packet { id: 47, ..Default::default() });
    for input in [unexpected_reply.as_slice(), &[5, 0, 0, 0, 0, 0, 0, 0, 7]] {
        let result = std::panic::catch_unwind(|| run_service_with_io(true, input, io::sink()));
        assert!(result.is_err());
    }
}
