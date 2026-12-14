"""Adversarial metadata controls; no media or external dependency needed."""
import copy
import unittest

from decoder_stream_identity import DEMUXER, header_key, signatures


def fixture():
    return dict(streams=[dict(index=0, codec_type="video", codec_name="h264",
                             is_avc="true", extradata_hash="SHA256:" + "a" * 64,
                             disposition={"attached_pic": 0, "dependent": 0},
                             time_base="1/1000", duration="2", width=320, height=180,
                             start_pts=0, duration_ts=2000, pix_fmt="yuv420p",
                             start_time="0", sample_aspect_ratio="1:1")],
                format=dict(format_name=DEMUXER, start_time="0", duration="2",
                            filename="private.mp4", nb_streams=1),
                packets=[dict(codec_type="video", stream_index=0, pts=i * 1000,
                              dts=i * 1000, duration=1000, size="100",
                              flags="K__" if i == 0 else "___", pos=str(i * 100),
                              data_hash="SHA256:" + str(i) * 64) for i in range(2)])


class StreamIdentityTests(unittest.TestCase):
    def test_remux_same_parameters_ignore_physical_positions(self):
        a = fixture()
        b = copy.deepcopy(a)
        b["format"].update(filename="other.mp4", nb_streams=2, size="400")
        b["streams"][0]["index"] = 1
        for p in b["packets"]:
            p.update(pos="500", stream_index=1)
        self.assertIsNotNone(signatures(a)[1])
        self.assertEqual(signatures(a), signatures(b))

    def test_rotation_and_packet_side_data_refuse_identity(self):
        for section in ("streams", "packets"):
            a = fixture()
            b = copy.deepcopy(a)
            b[section][0]["side_data_list"] = [{"side_data_type": "Display Matrix", "rotation": 90}]
            self.assertEqual(signatures(a)[0], signatures(b)[0])
            self.assertIsNone(signatures(b)[1])

    def test_exact_timeline_and_extradata_change_signature(self):
        a = fixture()
        for field, value in (("pts", 1), ("dts", -1), ("duration", 999)):
            b = copy.deepcopy(a)
            b["packets"][0][field] = value
            self.assertEqual(signatures(a)[0], signatures(b)[0])
            self.assertNotEqual(signatures(a)[1], signatures(b)[1])
        b = copy.deepcopy(a)
        b["streams"][0]["extradata_hash"] = "SHA256:" + "b" * 64
        self.assertNotEqual(signatures(a)[1], signatures(b)[1])

    def test_missing_and_unknown_fields_refuse(self):
        for field in ("extradata_hash", "time_base", "start_pts", "width", "sample_aspect_ratio"):
            a = fixture()
            del a["streams"][0][field]
            self.assertIsNone(signatures(a)[1])
        a = fixture()
        a["packets"][0]["unknown"] = "unmodeled"
        self.assertIsNone(signatures(a)[1])
        a = fixture()
        a["packets"][0]["flags"] = "D"
        self.assertIsNone(signatures(a)[1])

    def test_packet_order_and_different_demuxer(self):
        a = fixture()
        b = copy.deepcopy(a)
        b["packets"].reverse()
        self.assertNotEqual(signatures(a)[0], signatures(b)[0])
        self.assertIsNone(signatures(b)[1])
        b = copy.deepcopy(a)
        b["format"]["format_name"] = "matroska,webm"
        self.assertEqual(signatures(a)[0], signatures(b)[0])
        self.assertIsNone(signatures(b)[1])

    def test_hash_and_empty_packets_reject(self):
        a = fixture()
        a["packets"][0]["data_hash"] = "missing"
        self.assertEqual(signatures(a)[:2], (None, None))
        a["packets"] = []
        self.assertEqual(signatures(a)[:2], (None, None))

    def test_header_shortlist_omits_packet_count_but_is_not_identity(self):
        a = fixture()
        b = copy.deepcopy(a)
        b["streams"][0]["nb_read_packets"] = "2"
        b["packets"][1]["data_hash"] = "SHA256:" + "f" * 64
        self.assertIsNotNone(header_key(a))
        self.assertEqual(header_key(a), header_key(b))
        self.assertNotEqual(signatures(a)[1], signatures(b)[1])

    def test_header_screen_rejects_rotation_and_distinguishes_timeline(self):
        a = fixture()
        b = copy.deepcopy(a)
        b["streams"][0]["side_data_list"] = [{"rotation": 90}]
        self.assertIsNone(header_key(b))
        b = copy.deepcopy(a)
        b["format"]["start_time"] = "1"
        self.assertNotEqual(header_key(a), header_key(b))
