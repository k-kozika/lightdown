import { useRef, useState } from "react";
import { Box, Button, LinearProgress, Stack, Typography } from "@mui/material";
import DriveFolderUploadOutlined from "@mui/icons-material/DriveFolderUploadOutlined";
import FileCopyOutlined from "@mui/icons-material/FileCopyOutlined";
import FolderOutlined from "@mui/icons-material/FolderOutlined";
import InsertDriveFileOutlined from "@mui/icons-material/InsertDriveFileOutlined";
import StopRounded from "@mui/icons-material/StopRounded";
import UploadOutlined from "@mui/icons-material/UploadOutlined";
import { msg } from "./messages";
import { dropped, selected, type SelectedFile } from "./files";
import { Panel, type PanelProps } from "./Panel";
import { list, item } from "./theme";

export function SharePanel({ session, view, reset, showError }: PanelProps) {
  const [drag, setDrag] = useState(false);
  const [indexing, setIndexing] = useState(false);
  const files = useRef<HTMLInputElement>(null);
  const folder = useRef<HTMLInputElement>(null);
  const generation = useRef(0);
  async function publish(selection: Promise<SelectedFile[]> | SelectedFile[]) {
    if (!session || indexing) return;
    reset();
    const version = ++generation.current;
    setIndexing(true);
    try {
      const input = await selection;
      if (version === generation.current) await session.share(input);
    } catch (e) {
      if (version === generation.current) showError(e);
    } finally {
      setIndexing(false);
    }
  }

  const shared = view?.shared ?? [];
  return (
    <Panel
      title={msg.share}
      hint={`${msg.share_hint} ${msg.keep_open}`}
      color="primary"
      icon={<UploadOutlined />}
    >
      <input
        ref={files}
        hidden
        type="file"
        multiple
        onChange={(e) => {
          if (e.target.files?.length) void publish(selected(e.target.files));
          e.target.value = "";
        }}
      />
      <input
        ref={(el) => {
          folder.current = el;
          el?.setAttribute("webkitdirectory", "");
        }}
        hidden
        type="file"
        multiple
        onChange={(e) => {
          if (e.target.files?.length) void publish(selected(e.target.files));
          e.target.value = "";
        }}
      />
      {!shared.length && !indexing ? (
        <Stack
          spacing={2}
          sx={{
            border: "1.5px dashed",
            borderColor: drag ? "primary.main" : "#b4bcec",
            bgcolor: drag ? "#e7eaff" : "#f8f9ff",
            color: "#364292",
            borderRadius: 1.5,
            alignItems: "center",
            justifyContent: "center",
            px: 1.5,
            py: { xs: 2.5, sm: 4 },
            flex: 1,
          }}
          onDragOver={(e) => {
            e.preventDefault();
            if (session) setDrag(true);
          }}
          onDragLeave={(e) => {
            if (!(e.relatedTarget instanceof Node && e.currentTarget.contains(e.relatedTarget)))
              setDrag(false);
          }}
          onDrop={(e) => {
            e.preventDefault();
            setDrag(false);
            if (session) void publish(dropped(e.dataTransfer));
          }}
        >
          <Box
            sx={{
              display: "grid",
              placeItems: "center",
              width: 72,
              height: 72,
              borderRadius: "50%",
              bgcolor: "#e5e9ff",
              color: "primary.main",
            }}
          >
            <DriveFolderUploadOutlined sx={{ fontSize: 40 }} />
          </Box>
          <Typography variant="body2" sx={{ fontWeight: 650, textAlign: "center" }}>
            {msg.drop_files}
          </Typography>
          <Stack
            direction={{ xs: "column", sm: "row" }}
            spacing={1.25}
            sx={{ width: { xs: "100%", sm: "auto" }, flexWrap: "wrap", justifyContent: "center" }}
          >
            <Button
              disabled={!session}
              startIcon={<FileCopyOutlined />}
              onClick={() => files.current?.click()}
            >
              {msg.pick_files}
            </Button>
            <Button
              variant="outlined"
              disabled={!session}
              startIcon={<FolderOutlined />}
              onClick={() => folder.current?.click()}
            >
              {msg.pick_folder}
            </Button>
          </Stack>
        </Stack>
      ) : (
        <>
          <Typography role="status" variant="body2" sx={{ fontWeight: 650 }}>
            {indexing ? msg.indexing : msg.shared_count(shared.length)}
          </Typography>
          {indexing && <LinearProgress aria-label={msg.indexing} />}
          <Box component="ul" sx={list}>
            {shared.map((path) => (
              <Box component="li" key={path} sx={{ ...item, px: 1.5, gap: 1 }}>
                <InsertDriveFileOutlined fontSize="small" />
                <bdi>{path}</bdi>
              </Box>
            ))}
          </Box>
          <Button
            variant="outlined"
            color="error"
            startIcon={<StopRounded />}
            onClick={() => {
              generation.current++;
              session?.stopSharing();
              reset();
            }}
          >
            {msg.stop_sharing}
          </Button>
        </>
      )}
    </Panel>
  );
}
