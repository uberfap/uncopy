import type { PairSide,PairView } from "./pair-report";

// This is an evidence inventory for the source hypothetically removed,
// not a prediction of loss or a deletion recommendation.
export function retention(view:PairView,keep:PairSide) {
  const other=keep==="left"?"right":"left";
  const c=view.coverage[other];
  const inventory=view.tracks[other];
  return {
    keep,other,
    visual:c.visual,acoustic:c.acoustic,
    inventoryStatus:inventory.status,
    tracks:inventory.streams.map(track=>{
      let status="unverified";
      if(track.metadata?.status==="same_file_content") status="same_file_content";
      else if(track.audio?.status==="equal_samples") status="equal_decoded_samples";
      else if(track.metadata?.status==="no_same_kind_stream_reported") status="no_same_kind_stream_reported";
      else if(track.audio?.status==="no_equal_samples_reported") status="no_equal_samples_reported";
      else if(track.audio?.status==="incomplete") status="incomplete";
      return {index:track.index,kind:track.kind,codec:track.codec,status};
    }),
  };
}
