use hayate::js::{Limits, ScriptPage, Value};

#[test]
fn rtc_signaling_values_round_trip_without_advertising_peer_transport() {
    let mut page = ScriptPage::parse(
        "<!doctype html><title>RTC signaling</title>",
        Limits::default(),
    );
    let result = page.evaluate(r#"
      const c = new RTCIceCandidate({sdpMid:'data',candidate:'candidate:12 1 UDP 1234 192.0.2.5 4321 typ srflx raddr 10.0.0.1 rport 5555'});
      const x = new RTCIceCandidate(c.toJSON());
      const s = new RTCSessionDescription({type:'offer',sdp:'v=0\r\n'});
      let rejected = false;
      try { new RTCSessionDescription({type:'oops'}); } catch(e) { rejected = e.name === 'TypeError'; }
      rejected && x.foundation === '12' && x.component === 'rtp' && x.protocol === 'udp' &&
      x.port === 4321 && x.relatedPort === 5555 && x.relatedAddress === '10.0.0.1' &&
      new RTCIceCandidate({sdpMLineIndex:0}).address === null && s.toJSON().sdp === 'v=0\r\n' &&
      typeof RTCPeerConnection === 'undefined'
    "#).unwrap();
    assert_eq!(result, Value::Boolean(true));
}
