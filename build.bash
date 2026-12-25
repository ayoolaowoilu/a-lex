git add .
git commit -m "Bug : The CLI was creating /api//login: it appended login after an empty segment in /api/. I fixed the URL to be /api/login"
git push origin main
git tag v0.1.2
git push origin v0.1.2