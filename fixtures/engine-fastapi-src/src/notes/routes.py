import json
from pathlib import Path

from fastapi import APIRouter, BackgroundTasks, File, Form, Request, UploadFile
from fastapi.responses import HTMLResponse
from fastapi.templating import Jinja2Templates

HERE = Path(__file__).parent
templates = Jinja2Templates(directory=str(HERE / "templates"))
router = APIRouter()


def load_notes():
    return json.loads((HERE / "data" / "seed.json").read_text())


@router.get("/notes", response_class=HTMLResponse)
def notes_page(request: Request):
    wanted = request.query_params.get("tag")
    language = request.headers.get("accept-language", "en")
    return templates.TemplateResponse(
        request, "index.html", {"notes": load_notes(), "tag": wanted, "language": language}
    )


@router.post("/notes")
def add_note(
    background: BackgroundTasks,
    title: str = Form(...),
    body: str = Form(""),
):
    background.add_task(print, title)
    return {"title": title, "body": body}


@router.post("/upload")
async def upload(file: UploadFile, label: str = File(None)):
    return {"name": file.filename}


@router.post("/raw")
async def raw(request: Request):
    data = await request.json()
    return {"owner": data.get("owner"), "trace": request.cookies.get("trace")}
