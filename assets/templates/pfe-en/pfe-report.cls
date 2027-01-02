% The layout of the report. The texts are in main.tex and in the folder chapters.
\NeedsTeXFormat{LaTeX2e}
\ProvidesClass{pfe-report}
\LoadClassWithOptions{report}

\RequirePackage{fontspec}
\setmainfont{texgyretermes}[Extension=.otf, UprightFont=*-regular, BoldFont=*-bold,
  ItalicFont=*-italic, BoldItalicFont=*-bolditalic]
\RequirePackage[a4paper,margin=2.5cm,headheight=15pt]{geometry}
\RequirePackage{graphicx}
\RequirePackage{xcolor}
\RequirePackage{tabularx}
\RequirePackage{booktabs}
\RequirePackage{setspace}
\RequirePackage{float}
\RequirePackage{fancyhdr}
\RequirePackage[font=small,labelfont=bf]{caption}
\RequirePackage[hidelinks]{hyperref}

\definecolor{accent}{HTML}{013873}
\graphicspath{{images/}}
\setlength{\parskip}{1ex}
\hyphenpenalty=10000
\exhyphenpenalty=10000
\emergencystretch=3em

% Header and footer.
\newcommand{\institute}{}
\renewcommand{\chaptermark}[1]{\markboth{#1}{}}
\renewcommand{\sectionmark}[1]{}
\fancypagestyle{plain}{%
  \fancyhf{}%
  \fancyhead[L]{\small\scshape\nouppercase{\leftmark}}%
  \fancyfoot[L]{\small\institute}%
  \fancyfoot[R]{\small Page \thepage}%
  \renewcommand{\headrulewidth}{0.5pt}%
  \renewcommand{\footrulewidth}{0.5pt}%
}
\pagestyle{plain}

% The start of a chapter: its number in a box, a line and the title.
\renewcommand{\@makechapterhead}[1]{{%
  \parindent\z@
  \ifnum\c@secnumdepth>\m@ne
    {\large\@chapapp\par}\vspace{4pt}%
    \colorbox{accent}{\makebox[14mm]{\rule[-4mm]{0pt}{13mm}\color{white}\Huge\bfseries\thechapter}}\par
    \vspace{14pt}%
  \fi
  \@makeschapterhead{#1}}}
\renewcommand{\@makeschapterhead}[1]{{%
  \parindent\z@
  {\color{accent}\rule{\linewidth}{1pt}}\par
  \vspace{6pt}%
  {\raggedright\Huge\bfseries #1\par}%
  \vspace{30pt}}}

% The lists behind the table of contents.
\newcommand{\allthelists}{%
  \begin{spacing}{1}%
    \tableofcontents
    \clearpage
    \addcontentsline{toc}{chapter}{\listfigurename}\listoffigures
    \clearpage
    \addcontentsline{toc}{chapter}{\listtablename}\listoftables
  \end{spacing}%
  \clearpage}
\newcommand{\bibliographyincontents}{\addcontentsline{toc}{chapter}{\bibname}}

% A box where a picture of yours will go.
\newcommand{\pictureplace}[1]{\fbox{\parbox[c][5cm][c]{0.8\linewidth}{\centering #1}}}

% The cover.
\newcommand{\doublerule}{\rule{0.5\linewidth}{1.5pt}\\[-9pt]\rule{0.5\linewidth}{0.5pt}}
\newcommand{\coverlogo}{\IfFileExists{images/logo.png}{\includegraphics[width=\linewidth,height=2.5cm,keepaspectratio]{logo.png}}{}}
\newcommand{\covertitle}{\@title}
\newcommand{\coverauthor}{\@author}

